//! Name resolution: the module's declarations, its imports, and the signatures the checker
//! needs before it looks at any body.

use crate::ast::{self, Expr, ExprKind, Item, MergeSpec, TypeExpr, TypeExprKind, UnOp};
use crate::diag::{Diagnostic, Span};
use crate::ids::IdsLock;
use crate::meta::PackageMeta;
use crate::prims;
use crate::types::{EffectClass, MergeKind, Ty, TypeKey};
use std::collections::{BTreeSet, HashMap, HashSet};

mod effects;
mod model;
mod templates;
mod text;
mod triggers;
mod views;

pub(crate) use model::shortcut_key;
pub use model::*;
pub use text::*;

/// A view expanded where it is called ([`crate::checker`]'s templates): generic, or taking view
/// state, functions or views of an item. It has no function of its own.
#[derive(Clone, Debug)]
pub struct Template {
    /// The package whose names its body sees: `None` for the module's own, `std` for the library's.
    pub ns: Option<String>,
    pub decl: ast::ViewDecl,
    /// The id the view is declared by in the package's ids lock. A template another package
    /// declared keeps none: its ids are its own package's.
    pub id: Option<String>,
}

/// The source of templates another package declared, placed past [`crate::diag::TEMPLATE_SPACE`]:
/// an error in a body expanded from it names `path` and its line there.
#[derive(Clone, Debug)]
pub struct TemplateSource {
    pub path: String,
    pub text: String,
    pub base: usize,
}

#[derive(Clone, Debug)]
pub struct Import {
    pub alias: String,
    pub app: String,
    /// The package whose `template view`s read this one by `alias` (`Some("so.tilo.settings")` for
    /// `tilo.accounts`): a view expands in the scope of the package that declared it, so its names
    /// resolve there, and the package that shows it reaches nothing new by it. `None` for the
    /// module's own `use`s, the only ones its code reads.
    pub template_of: Option<String>,
    /// The ids of the package's root types: what a scenario may reach with `root alias.T`.
    pub roots: Vec<String>,
    /// The ids among them each device keeps its own: its app's to read, never another package's.
    pub device_roots: Vec<String>,
    /// Its named roots (`root notes: Notes`) and their type ids: `alias.notes` reaches one.
    pub named_roots: Vec<(String, String)>,
    /// The names among them of which the package keeps one for each document and none for the
    /// workspace: `alias.name` alone names none of them.
    pub each_document: Vec<String>,
    /// The ids the package was published under before: `use` and a full path under one of them name
    /// it.
    pub previously: Vec<String>,
}

/// What a place's options say: the key that opens it while its window has the keyboard
/// (`key: "2"`), as an action's shortcut is written, and its icon (`icon: .layers`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PlaceOpts {
    pub key: Option<String>,
    pub icon: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct Env {
    pub app: String,
    pub types: Vec<TypeInfo>,
    pub callables: Vec<Callable>,
    /// Each action the module declares, by its declaration's node: where it stands among the
    /// callables. Two actions may share a name, each on its own resource type, so a declaration
    /// finds its own by this and never by its name.
    pub actions: HashMap<ast::NodeId, usize>,
    pub imports: Vec<Import>,
    /// The `use`s of this package's source, `(alias, app)`, each resolving the id the package has
    /// now: what a package that expands one of its views reads its names by.
    pub uses: Vec<(String, String)>,
    /// The `use`s of each imported package, by its app id: the scope its `template view`s see
    /// wherever they expand.
    pub package_uses: HashMap<String, Vec<(String, String)>>,
    /// The packages whose declarations are here only for their templates to resolve: what an
    /// expanded view names that the module's own code does not `use`.
    pub template_deps: Vec<String>,
    /// The ids of every package this compile was given, named with `use` or not: the packages a
    /// raw action address could name, which one it does not `use` is a call nothing reaches.
    pub known_packages: BTreeSet<String>,
    /// The apps the module names with `use`: an unqualified type name one of them declares is what
    /// the module means before one a package the platform put in scope declares, and one of the
    /// module's own is what it means before either.
    pub named_imports: BTreeSet<String>,
    /// `view#anchor` to id.
    pub anchors: HashMap<String, String>,
    /// `view.show.place` ([`crate::ids::place_key`]) to id: the places a view's window can be
    /// opened at (`on show week: ...`).
    pub places: HashMap<String, String>,
    /// The key that opens each place while its window has the keyboard, and its icon, by the
    /// key [`Self::places`] holds it under: what its options say (`(key: "2", icon: .layers)`).
    pub place_opts: HashMap<String, PlaceOpts>,
    pub enums: Vec<EnumInfo>,
    pub roots: Vec<TypeKey>,
    /// The roots each device keeps its own (`device root readings: Readings`), among [`Self::roots`].
    pub device_roots: Vec<TypeKey>,
    /// The app's preferences types (`prefs Preferences { ... }`): roots read from the settings
    /// service (`settings/apps/<app>`) and changed through its setters, and never documents of
    /// the app's own.
    pub prefs: Vec<TypeKey>,
    pub named_roots: Vec<(String, TypeKey)>,
    /// `type Name = T` naming a type that is not a container, as its written form.
    pub aliases: Vec<(TypeKey, Ty)>,
    pub default_views: Vec<(TypeKey, String)>,
    /// `window: v for R` in the app's header: the root the app's window opens and the view it
    /// opens it with, where that is not its first root's default view.
    pub window: Option<(TypeKey, String)>,
    /// The view state every view declares.
    pub states: Vec<StateInfo>,
    pub row_views: Vec<(TypeKey, String)>,
    /// `place view v for T`: the type and the view's name.
    pub place_views: Vec<(TypeKey, String)>,
    /// `views a, b for T`: the type, the views in the order written, and where the declaration
    /// stands.
    pub views_of: Vec<(TypeKey, Vec<crate::resolve::ViewsInfo>, Span)>,
    /// The functions of action parameters' defaults, numbered after the presentation views.
    pub defaults: Vec<DefaultFn>,
    /// The toolkit's components, the package `ui`.
    pub toolkit: Option<&'static crate::toolkit::Catalogue>,
    pub templates: Vec<Template>,
    /// Where the templates of other packages were written, by their place in the span space.
    pub template_sources: Vec<TemplateSource>,
    /// The toolkit component each of the module's views makes, by the view's name: views are
    /// components.
    pub view_makes: HashMap<String, String>,
    /// The apps a program may read beyond those it holds, by the name programs call them and their
    /// id: what `grep(re, in: chat)` names.
    pub sources: Vec<(String, String)>,
    /// A session's environment: the agent library's words ([`crate::agent`]) are in scope without a
    /// `use`, as `std` is in every package.
    pub session: bool,
    pub triggers: Vec<TriggerInfo>,
    /// The packages written outside tilolang, by their app: a native app's published metadata, or
    /// the host's own. Their actions run in the host with the values they are given, where a
    /// tilolang action takes only resources for its record parameters ([`Self::is_native`]).
    pub native: BTreeSet<String>,
}

/// A trigger resolved: what runs, for which resources, and when.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TriggerInfo {
    pub name: String,
    pub id: String,
    pub doc: String,
    pub action: String,
    pub ty: String,
    pub args: Vec<TriggerArg>,
    pub when: TriggerWhen,
    /// The `Text` field naming the device the action's effect lands on (`on t.device`): empty in
    /// a record means every device of the person's.
    pub device: Option<FieldId>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TriggerArg {
    Target,
    /// A root record of the package, by its type's id.
    Root(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TriggerWhen {
    /// At each multiple of these seconds, counted from the epoch.
    Every(i64),
    /// At the instant the resource's field (by id) holds.
    At(FieldId),
}

/// The id of a field a trigger reads its instant from.
pub type FieldId = String;

impl Env {
    /// The type of the items the collection `field` of the named root `root` holds, when it is a
    /// collection of records: what a window of an app with `document: root.field` shows one of.
    pub fn root_items(&self, root: &str, field: &str) -> Option<&TypeKey> {
        let (_, key) = self.named_roots.iter().find(|(n, _)| n == root)?;
        let info = self.type_info(key)?;
        match &info.fields.iter().find(|f| f.name == field)?.ty {
            Ty::Collection(item) => match item.as_ref() {
                Ty::Record(key) => Some(key),
                _ => None,
            },
            _ => None,
        }
    }

    pub fn type_info(&self, key: &TypeKey) -> Option<&TypeInfo> {
        self.types.iter().find(|t| &t.key == key)
    }

    /// The types `name` names, the ones the module means first: its own, then those of the packages
    /// it names with `use`, then those of the packages in scope without being named (the library's,
    /// the toolkit's, a session's agent words). A caller that needs the one type a bare name means
    /// takes the first layer that holds any: several in it are still several.
    #[must_use]
    pub fn types_named(&self, name: &str) -> Vec<&TypeInfo> {
        self.types_matching(name, true)
    }

    /// [`Self::types_named`], matched by case too when `exact` is not set.
    fn types_matching(&self, name: &str, exact: bool) -> Vec<&TypeInfo> {
        let matches = |t: &&TypeInfo| {
            if exact {
                t.key.name == name
            } else {
                t.key.name.eq_ignore_ascii_case(name)
            }
        };
        let all: Vec<&TypeInfo> = self.types.iter().filter(matches).collect();
        let own: Vec<&TypeInfo> = all
            .iter()
            .copied()
            .filter(|t| t.key.app == self.app)
            .collect();
        if !own.is_empty() {
            return own;
        }
        let named: Vec<&TypeInfo> = all
            .iter()
            .copied()
            .filter(|t| self.named_imports.contains(&t.key.app))
            .collect();
        if !named.is_empty() {
            return named;
        }
        all
    }

    pub fn enum_info(&self, key: &TypeKey) -> Option<&EnumInfo> {
        self.enums.iter().find(|t| &t.key == key)
    }

    pub fn own_enum(&self, name: &str) -> Option<&EnumInfo> {
        self.enums
            .iter()
            .find(|t| t.key.app == self.app && t.key.name == name)
    }

    pub fn own_type(&self, name: &str) -> Option<&TypeInfo> {
        self.types
            .iter()
            .find(|t| t.key.app == self.app && t.key.name == name)
    }

    /// The action the module's declaration `a` declares.
    pub fn own_action(&self, a: &ast::ActionDecl) -> Option<&Callable> {
        self.callables.get(*self.actions.get(&a.node)?)
    }

    pub fn own_callable(&self, name: &str) -> Option<&Callable> {
        self.callables
            .iter()
            .find(|c| c.own && c.access != Access::Scenario && c.name == name)
    }

    pub fn scenario(&self, name: &str) -> Option<&Callable> {
        self.callables
            .iter()
            .find(|c| c.own && c.access == Access::Scenario && c.name == name)
    }

    pub fn row_view(&self, key: &TypeKey) -> Option<&Callable> {
        let (_, name) = self.row_views.iter().find(|(k, _)| k == key)?;
        self.callables.iter().find(|c| {
            c.app == key.app
                && c.access != Access::Scenario
                && c.kind == CKind::View
                && &c.name == name
        })
    }

    pub fn template(&self, ns: Option<&str>, name: &str) -> Option<&Template> {
        self.templates
            .iter()
            .find(|t| t.ns.as_deref() == ns && t.decl.name.name == name)
    }

    /// Adds the standard library, `std`, as the package it is. Its own module is not an import of
    /// itself: it calls its views by its own name.
    pub fn add_std(&mut self) {
        if self.app == crate::stdlib::APP {
            self.imports.push(Import {
                alias: crate::stdlib::NS.to_string(),
                app: self.app.clone(),
                template_of: None,
                roots: Vec::new(),
                device_roots: Vec::new(),
                named_roots: Vec::new(),
                each_document: Vec::new(),
                previously: Vec::new(),
            });
            return;
        }
        self.add_import(crate::stdlib::NS, crate::stdlib::meta());
        let (path, text) = crate::stdlib::template_source();
        self.template_sources.push(TemplateSource {
            path: path.to_owned(),
            text: text.to_owned(),
            base: crate::diag::TEMPLATE_SPACE,
        });
        self.templates
            .extend(crate::stdlib::templates().iter().map(|decl| Template {
                ns: Some(crate::stdlib::APP.to_string()),
                decl: decl.clone(),
                id: None,
            }));
    }

    /// Adds the agent library, `tilo.agent`, as the package a session has by default: its words are
    /// host imports the checker lowers (see [`crate::agent`]).
    pub fn add_agent(&mut self) {
        self.add_import(crate::agent::NS, crate::agent::meta());
    }

    /// The action `name` offered on the resource type `key`: the one, of any package, taking a
    /// resource of that type first. An action's name belongs to its resource type, so a Wi-Fi
    /// network's `join` and a saved network's are two actions, and `n.join()` is the one of
    /// `n`'s type.
    pub fn action_on(&self, key: &TypeKey, name: &str) -> Option<&Callable> {
        self.callables.iter().find(|c| {
            c.kind == CKind::Action
                && c.name == name
                && !c.hidden()
                && c.access != Access::Private
                && matches!(c.params.first().map(|p| &p.ty), Some(Ty::Record(on)) if on == key)
        })
    }

    /// The actions of `app` named `name` (the module's own when `own`), one for each resource
    /// type it is offered on: more than one when two of its types each have an action of that
    /// name, which the resource a call names first chooses between.
    pub fn actions_named(&self, own: bool, app: &str, name: &str) -> Vec<&Callable> {
        self.callables
            .iter()
            .filter(|c| {
                c.kind == CKind::Action
                    && c.own == own
                    && c.app == app
                    && c.name == name
                    && c.access != Access::Scenario
            })
            .collect()
    }

    pub fn foreign_callable(&self, app: &str, name: &str) -> Option<&Callable> {
        self.callables
            .iter()
            .find(|c| !c.own && c.app == app && c.name == name)
    }

    /// [`Self::foreign_callable`], where `from_template_of` is the mark a name rewritten at import
    /// carries: a private callable is found only when the mark names its own package.
    pub fn foreign_callable_marked(
        &self,
        app: &str,
        name: &str,
        from_template_of: Option<&str>,
    ) -> Option<&Callable> {
        self.callables
            .iter()
            .find(|c| !c.own && c.app == app && c.name == name && c.callable_by(from_template_of))
    }

    /// An import named by alias or by full app id: one the module's own code `use`s, never one
    /// brought in for a `template view` of another package ([`Self::find_import_for`]).
    pub fn find_import(&self, path: &str) -> Option<&Import> {
        self.imports
            .iter()
            .filter(|i| i.template_of.is_none())
            .find(|i| i.alias == path)
            .or_else(|| {
                self.imports
                    .iter()
                    .filter(|i| i.template_of.is_none())
                    .find(|i| i.app == path)
            })
            .or_else(|| {
                self.imports
                    .iter()
                    .filter(|i| i.template_of.is_none())
                    .find(|i| i.previously.iter().any(|old| old == path))
            })
    }

    /// The import `path` names where code sees the names of the package `ns` — the package whose
    /// `template view` is expanding, `None` for the module's own: its `use`s are the ones read
    /// (`accounts.X` in a `so.tilo.settings` template is `tilo.accounts.X`, whether the module
    /// showing it imports that package, names `accounts` for another, or neither). A name the
    /// package does not import is the module's own, as anywhere else.
    #[must_use]
    pub fn find_import_for(&self, ns: Option<&str>, path: &str) -> Option<&Import> {
        if let Some(ns) = ns {
            if let Some(app) = self
                .package_uses
                .get(ns)
                .and_then(|uses| uses.iter().find(|(alias, _)| alias == path))
                .map(|(_, app)| app)
            {
                return self.import_by_app(app);
            }
            if let Some(import) = self
                .imports
                .iter()
                .filter(|i| i.template_of.as_deref() == Some(ns))
                .find(|i| i.alias == path || i.app == path)
            {
                return Some(import);
            }
        }
        self.find_import(path)
    }

    /// The import of `app`, by its id or one it was published under before, whichever scope it
    /// was added for.
    fn import_by_app(&self, app: &str) -> Option<&Import> {
        self.imports
            .iter()
            .find(|i| i.app == app || i.previously.iter().any(|old| old == app))
    }

    /// The package `path` names in the scope of `ns` — `accounts` is `tilo.accounts` in a
    /// `so.tilo.settings` view — where this build holds no package of it: what a caller is told
    /// instead of an unknown name, since nothing it writes makes the view resolve.
    #[must_use]
    pub fn missing_template_dep(&self, ns: Option<&str>, path: &str) -> Option<&str> {
        let ns = ns?;
        let app = self
            .package_uses
            .get(ns)?
            .iter()
            .find(|(alias, _)| alias == path)
            .map(|(_, app)| app.as_str())?;
        self.import_by_app(app).is_none().then_some(app)
    }

    /// Resolves the app part of a reference literal and its type name.
    pub fn resolve_ref(&self, app: &str, ty: &str) -> Option<&TypeInfo> {
        self.resolve_ref_in(None, app, ty)
    }

    /// [`Self::resolve_ref`], where the reference stands in the code of the package `ns`
    /// ([`Self::find_import_for`]).
    pub fn resolve_ref_in(&self, ns: Option<&str>, app: &str, ty: &str) -> Option<&TypeInfo> {
        let want_app: Option<&str> = if app.is_empty() {
            None
        } else if app == self.app {
            Some(self.app.as_str())
        } else {
            self.find_import_for(ns, app).map(|i| i.app.as_str())
        };
        if !app.is_empty() && want_app.is_none() {
            return None;
        }
        let matches_name = |t: &&TypeInfo, exact: bool| {
            want_app.is_none_or(|a| t.key.app == a)
                && if exact {
                    t.key.name == ty
                } else {
                    t.key.name.eq_ignore_ascii_case(ty)
                }
        };
        if want_app.is_none() {
            // A bare type is the module's own where it has one, then a package's it names.
            return self
                .types_matching(ty, true)
                .into_iter()
                .next()
                .or_else(|| self.types_matching(ty, false).into_iter().next());
        }
        self.types
            .iter()
            .find(|t| matches_name(t, true))
            .or_else(|| self.types.iter().find(|t| matches_name(t, false)))
    }

    pub fn add_toolkit(&mut self) {
        self.imports.push(Import {
            alias: crate::toolkit::UI_ALIAS.to_string(),
            app: crate::toolkit::UI_APP.to_string(),
            template_of: None,
            roots: Vec::new(),
            device_roots: Vec::new(),
            named_roots: Vec::new(),
            each_document: Vec::new(),
            previously: Vec::new(),
        });
        self.toolkit = Some(crate::toolkit::catalogue());
        self.enums.extend(crate::toolkit::enums());
    }

    /// Whether `app` is written outside tilolang: its actions run in the host, which takes the
    /// argument values it is given, a record value among them.
    #[must_use]
    pub fn is_native(&self, app: &str) -> bool {
        self.native.contains(app)
    }

    /// The component `name` of the toolkit, when `path` names the toolkit's package.
    pub fn component(
        &self,
        path: &str,
        name: &str,
    ) -> Option<&'static crate::toolkit::Description> {
        let import = self.find_import(path)?;
        if import.app != crate::toolkit::UI_APP {
            return None;
        }
        self.toolkit?.get(name)
    }

    pub fn add_import(&mut self, alias: &str, meta: &PackageMeta) {
        self.add_import_of(alias, meta, None);
    }

    /// [`Self::add_import`], for a package only a `template view` of `template_of` reads by
    /// `alias`: the module's own code reaches nothing by it.
    pub fn add_import_of(&mut self, alias: &str, meta: &PackageMeta, template_of: Option<&str>) {
        // A package written outside tilolang carries no module: nothing was compiled for it.
        if meta.module_hash.is_empty() {
            self.native.insert(meta.app.clone());
        }
        self.package_uses
            .entry(meta.app.clone())
            .or_insert_with(|| meta.uses_as.clone());
        self.imports.push(Import {
            alias: alias.to_string(),
            app: meta.app.clone(),
            template_of: template_of.map(str::to_owned),
            roots: meta.roots.clone(),
            device_roots: meta.device_roots.clone(),
            named_roots: meta
                .named_roots
                .iter()
                .map(|r| (r.name.clone(), r.ty.clone()))
                .collect(),
            each_document: meta.each_document.clone(),
            previously: meta.previously.clone(),
        });
        // The package's `template view`s: a caller elsewhere writes `alias.name(...)` with a block,
        // and the template expands there. Every unqualified name in its body is rewritten to the
        // package's own id before it is registered (`templates::qualify`), and its own `use` names
        // resolve in its scope (`Self::find_import_for`); the caller's block keeps the caller's
        // scope. One that does not parse is left out, and a call of it reads as a view the package
        // does not declare.
        let names = templates::PackageNames::of(meta);
        for template in &meta.templates {
            // The library's templates sit where they are in its source, which `add_std` placed;
            // another package's past it and every template placed before.
            let (_, library) = crate::stdlib::template_source();
            let in_library = (meta.app == crate::stdlib::APP)
                .then(|| library.find(&template.source))
                .flatten();
            let base = in_library.map_or_else(
                || {
                    self.template_sources
                        .iter()
                        .map(|s| s.base + s.text.len() + 1)
                        .chain([crate::diag::TEMPLATE_SPACE + library.len() + 1])
                        .max()
                        .unwrap_or(crate::diag::TEMPLATE_SPACE)
                },
                |at| crate::diag::TEMPLATE_SPACE + at,
            );
            let (parsed, diags) = crate::parser::parse_file_at(&template.source, base, 0);
            if !diags.is_empty() {
                continue;
            }
            if in_library.is_none() {
                self.template_sources.push(TemplateSource {
                    path: format!(
                        "{} of {}, template {}",
                        template.file, meta.app, template.name
                    ),
                    text: template.source.clone(),
                    base,
                });
            }
            for item in parsed.items {
                if let ast::Item::View(mut view) = item {
                    if !crate::checker::is_template(&view) {
                        continue;
                    }
                    templates::qualify(&mut view, &meta.app, &names);
                    self.templates.push(Template {
                        ns: Some(meta.app.clone()),
                        decl: view,
                        id: None,
                    });
                }
            }
        }
        let app = meta.app.clone();
        let field_info = |f: &crate::meta::FieldMeta| FieldInfo {
            name: f.name.clone(),
            id: f.id.clone(),
            ty: Ty::parse_meta(&f.ty, &app).unwrap_or(Ty::Error),
            merge: f.merge,
            secret: f.secret,
            readonly: f.readonly,
            label: f.label.clone(),
            changed: f.changed.clone(),
            doc: f.doc.clone(),
            default: f.default.clone(),
        };
        for e in &meta.enums {
            self.enums.push(EnumInfo {
                key: TypeKey {
                    app: app.clone(),
                    name: e.name.clone(),
                },
                id: e.id.clone(),
                doc: e.doc.clone(),
                variants: e
                    .variants
                    .iter()
                    .map(|v| VariantInfo {
                        name: v.name.clone(),
                        id: v.id.clone(),
                        doc: v.doc.clone(),
                        label: if v.label.is_empty() {
                            variant_label(&v.name, &v.doc)
                        } else {
                            v.label.clone()
                        },
                        icon: v.icon.clone(),
                        tone: v.tone.clone(),
                        fields: v.fields.iter().map(field_info).collect(),
                    })
                    .collect(),
            });
        }
        for a in &meta.aliases {
            if let Some(ty) = Ty::parse_meta(&a.ty, &app) {
                let key = TypeKey {
                    app: app.clone(),
                    name: a.name.clone(),
                };
                self.aliases.push((key, ty));
            }
        }
        for t in &meta.types {
            let fields = t.fields.iter().map(field_info).collect();
            self.types.push(TypeInfo {
                key: TypeKey {
                    app: app.clone(),
                    name: t.name.clone(),
                },
                id: t.id.clone(),
                doc: t.doc.clone(),
                fields,
                search: t.search.clone(),
                origin: t.origin.clone(),
                title: t.title.clone(),
                untitled: t.untitled.clone(),
                label: t.label.clone(),
                noun: t.noun.clone(),
                readers: t.readers.clone(),
                sealed: t.sealed,
                live: t.live.clone(),
            });
        }
        let params = |ps: &[crate::meta::ParamMeta]| -> Vec<ParamInfo> {
            ps.iter()
                .map(|p| ParamInfo {
                    name: p.name.clone(),
                    ty: Ty::parse_meta(&p.ty, &app).unwrap_or(Ty::Error),
                    default: p.default.as_ref().map(|d| ParamDefault {
                        export: d.export.clone(),
                        func: None,
                        text: d.text.clone(),
                    }),
                    place: p.place,
                    label: p.label.clone(),
                    entry: p.entry,
                    secret: p.secret,
                })
                .collect()
        };
        let result = |r: &Option<String>| {
            r.as_ref()
                .map_or(Ty::Unit, |t| Ty::parse_meta(t, &app).unwrap_or(Ty::Error))
        };
        for v in meta
            .views
            .iter()
            .filter(|v| v.presents.is_some() || v.row_of.is_some())
        {
            self.callables.push(Callable {
                kind: CKind::View,
                name: v.name.clone(),
                id: v.id.clone(),
                app: app.clone(),
                own: false,
                func: None,
                params: params(&v.params),
                result: Ty::View,
                class: None,
                uses: BTreeSet::new(),
                present: Presentation::default(),
                access: Access::Private,
                capture_protected: v.capture_protected,
            });
        }
        let mut add = |kind,
                       name: &str,
                       id: &str,
                       params,
                       result,
                       class,
                       uses,
                       present,
                       capture_protected| {
            self.callables.push(Callable {
                kind,
                name: name.to_string(),
                id: id.to_string(),
                app: app.clone(),
                own: false,
                func: None,
                params,
                result,
                class,
                uses,
                present,
                access: Access::Offered,
                capture_protected,
            });
        };
        for a in meta.callable_actions() {
            let present = Presentation {
                label: if a.label.is_empty() {
                    action_label(&a.name, &a.doc)
                } else {
                    a.label.clone()
                },
                icon: a.icon.clone(),
                role: a.role.clone(),
                view: a.present.clone(),
                label_text: None,
                icon_when: None,
                on: None,
                key: a.key.clone(),
                group: a.group.clone(),
                export: a.export.clone(),
                did: a.did.clone(),
                did_many: a.did_many.clone(),
                did_by: a.did_by.clone(),
                keywords: a.keywords.clone(),
                search: a.search.clone(),
                opens: a.opens.clone(),
                shows: a.shows.clone(),
                takes: a.takes.clone(),
                settles: a.settles.clone(),
                field: a.field.clone(),
            };
            add(
                CKind::Action,
                &a.name,
                &a.id,
                params(&a.params),
                result(&a.result),
                Some(a.class),
                effects::declared(&a.uses),
                present,
                false,
            );
        }
        for v in meta.offered_views() {
            add(
                CKind::View,
                &v.name,
                &v.id,
                params(&v.params),
                Ty::View,
                None,
                BTreeSet::new(),
                Presentation::default(),
                v.capture_protected,
            );
        }
        // The views a package does not offer — an action's presentation view, a loop's row view —
        // are its own helpers: source cannot call them (`Callable::private`), but a `template view`
        // can, since its body was rewritten at import with the package's mark.
        for rv in &meta.row_views {
            let ty = meta.types.iter().find(|t| t.id == rv.ty);
            let view = meta.views.iter().find(|v| v.id == rv.view);
            if let (Some(ty), Some(view)) = (ty, view) {
                let key = TypeKey {
                    app: app.clone(),
                    name: ty.name.clone(),
                };
                self.row_views.push((key, view.name.clone()));
            }
        }
        for f in &meta.fns {
            add(
                CKind::Fn,
                &f.name,
                &f.id,
                params(&f.params),
                Ty::parse_meta(&f.result, &app).unwrap_or(Ty::Error),
                None,
                BTreeSet::new(),
                Presentation::default(),
                false,
            );
        }
    }

    /// Adds the packages `of`'s `template view`s read by their own `use` names, and what those
    /// read in turn, each as a package only those templates reach: the view resolves its names
    /// wherever it expands, and the module's own code gains none of them.
    pub fn add_template_deps(&mut self, of: &str, available: &[PackageMeta]) {
        let mut pending = vec![of.to_owned()];
        let mut seen: HashSet<String> = HashSet::new();
        while let Some(app) = pending.pop() {
            if !seen.insert(app.clone()) {
                continue;
            }
            let uses = self.package_uses.get(&app).cloned().unwrap_or_default();
            for (alias, dep) in uses {
                if dep == self.app
                    || self.imports.iter().any(|i| {
                        i.template_of.is_none() && (i.app == dep || i.previously.contains(&dep))
                    })
                    || self
                        .imports
                        .iter()
                        .any(|i| i.template_of.as_deref() == Some(dep.as_str()))
                {
                    continue;
                }
                let Some(meta) = available
                    .iter()
                    .find(|m| m.app == dep || m.previously.contains(&dep))
                else {
                    continue;
                };
                // The package's views are the names its own templates call it by, whichever
                // alias the package importing it gives it.
                self.add_import_of(&alias, meta, Some(&meta.app));
                if !self.template_deps.contains(&meta.app) {
                    self.template_deps.push(meta.app.clone());
                }
                pending.push(meta.app.clone());
            }
        }
    }
}

pub fn default_alias(app: &str) -> String {
    app.rsplit('.').next().unwrap_or(app).replace('-', "_")
}

struct Resolver<'a> {
    env: std::borrow::Cow<'a, Env>,
    diags: &'a mut Vec<Diagnostic>,
    /// The package whose names the types resolved here see ([`Env::find_import_for`]): the one
    /// whose `template view` is expanding, `None` for the module's own.
    ns: Option<String>,
    own_types: HashSet<String>,
    own_enums: HashSet<String>,
    /// `type Name = T` of a type that is not a container: resolved where it is named.
    own_aliases: HashMap<String, TypeExpr>,
    /// The aliases being resolved, to refuse one that names itself.
    resolving: Vec<String>,
    /// The `shows:` entries that call a `fn`, checked once every callable is declared: the
    /// action's callable index, the entry's and where the call is written.
    shown_calls: Vec<(usize, usize, Span)>,
}

/// Resolve `module` against `lock` and `imports`. `app` is the id the module compiles as, when it
/// is not the one its `app` declaration names: a development build is its own app, so its kinds
/// and its records are its own too.
pub fn resolve(
    module: &ast::Module,
    lock: &IdsLock,
    imports: &[PackageMeta],
    app: Option<&str>,
    diags: &mut Vec<Diagnostic>,
) -> Env {
    let env = Env {
        app: app.map_or_else(|| module.app.id.clone(), str::to_owned),
        known_packages: imports.iter().map(|meta| meta.app.clone()).collect(),
        ..Env::default()
    };
    let mut r = Resolver {
        env: std::borrow::Cow::Owned(env),
        diags,
        ns: None,
        own_types: HashSet::new(),
        own_enums: HashSet::new(),
        own_aliases: HashMap::new(),
        resolving: Vec::new(),
        shown_calls: Vec::new(),
    };
    r.env.to_mut().add_import("host", &crate::host::host_meta());
    r.env.to_mut().add_toolkit();
    r.env.to_mut().add_std();
    r.imports(module, imports);
    r.types(module, lock);
    r.callables(module, lock);
    r.shown_calls();
    r.system_verbs();
    r.triggers(module, lock);
    for item in &module.items {
        if let Item::View(v) = item
            && let Some(made) = view_root_component(&v.body)
        {
            r.env.to_mut().view_makes.insert(v.name.name.clone(), made);
        }
    }
    r.package_decls(module);
    r.live_views(module);
    // After the roots are named: an action that opens files acts on one of them.
    r.opening_actions(module);
    r.one_shortcut_each(module);
    r.one_settler_each(module);
    r.env.into_owned()
}

impl Resolver<'_> {
    /// The verbs every resource has, offered on every record type the module can name: the
    /// system's Copy link, which the host serving the resource mints. A package declares none of
    /// them; a type whose meta already offers one (a native app's surface) keeps that one. The
    /// host answers a call of one by the verb its id ends in, never as a package's action.
    fn system_verbs(&mut self) {
        let app = self.env.app.clone();
        let types: Vec<TypeKey> = self.env.types.iter().map(|info| info.key.clone()).collect();
        for key in types {
            if self.env.action_on(&key, "share_link").is_some() {
                continue;
            }
            let own = key.app == app;
            self.env.to_mut().callables.push(Callable {
                kind: CKind::Action,
                name: "share_link".to_owned(),
                id: format!("{}#{}/share-link", key.app, key.name),
                app: key.app.clone(),
                own,
                func: None,
                params: vec![ParamInfo {
                    name: "resource".to_owned(),
                    ty: Ty::Record(key),
                    default: None,
                    place: false,
                    label: None,
                    entry: false,
                    secret: false,
                }],
                result: Ty::Text,
                class: Some(EffectClass::Read),
                uses: BTreeSet::new(),
                present: Presentation {
                    label: "Copy link".to_owned(),
                    ..Presentation::default()
                },
                access: Access::Offered,
                capture_protected: false,
            });
        }
    }
}

/// The toolkit component a view body makes: its one call, after its state and `let`s, when that is
/// `ui.X(...)`.
pub(crate) fn view_root_component(body: &[ast::UiStmt]) -> Option<String> {
    let mut calls = body
        .iter()
        .filter(|s| !matches!(s.kind, ast::UiKind::State(_) | ast::UiKind::Let { .. }));
    let one = calls.next()?;
    if calls.next().is_some() {
        return None;
    }
    let ast::UiKind::Call(c) = &one.kind else {
        return None;
    };
    let callee = match &c.call.kind {
        ExprKind::Call { callee, .. } => callee,
        _ => &c.call,
    };
    match &callee.kind {
        ExprKind::Field { base, name } if matches!(&base.kind, ExprKind::Ident(b) if b == "ui") => {
            Some(name.name.clone())
        }
        _ => None,
    }
}

fn id_of(lock: &IdsLock, name: &str) -> String {
    lock.get(name).unwrap_or_default().to_string()
}

fn name_case_ok(name: &str, upper: bool) -> bool {
    let first = name.chars().next().unwrap_or('a');
    if upper {
        first.is_ascii_uppercase()
    } else {
        !first.is_ascii_uppercase()
    }
}

mod types;

impl Resolver<'_> {
    /// The callable the module's action `a` declares.
    fn own_action(&self, a: &ast::ActionDecl) -> Option<&Callable> {
        self.env.own_action(a)
    }

    fn err(&mut self, code: &str, span: Span, msg: impl Into<String>) {
        self.diags.push(Diagnostic::new(code, span, msg));
    }

    fn imports(&mut self, module: &ast::Module, available: &[PackageMeta]) {
        for item in &module.items {
            let Item::Use(u) = item else { continue };
            let Some(meta) = find_package(available, &u.app) else {
                let known: Vec<&str> = available.iter().map(|m| m.app.as_str()).collect();
                let known = if known.is_empty() {
                    "none were provided".to_string()
                } else {
                    known.join(", ")
                };
                self.err(
                    "E015",
                    u.span,
                    format!(
                        "no package `{}` is available to import; available packages: {known}",
                        u.app
                    ),
                );
                continue;
            };
            let alias = u
                .alias
                .as_ref()
                .map_or_else(|| default_alias(&u.app), |a| a.name.clone());
            if self.env.imports.iter().any(|i| i.alias == alias) {
                self.err(
                    "E012",
                    u.span,
                    format!("the import name `{alias}` is used twice; give one `use` an `as` name"),
                );
                continue;
            }
            self.env.to_mut().add_import(&alias, meta);
            self.env.to_mut().named_imports.insert(meta.app.clone());
            self.env.to_mut().uses.push((alias, meta.app.clone()));
        }
        // The names the imported packages' `template view`s read: their own `use`s, which resolve
        // in their scope wherever the view expands.
        let imported: Vec<String> = self
            .env
            .imports
            .iter()
            .filter(|i| i.template_of.is_none())
            .map(|i| i.app.clone())
            .collect();
        for app in imported {
            if app != self.env.app {
                self.env.to_mut().add_template_deps(&app, available);
            }
        }
    }

    /// A type that says which field names its records names one: a text field of the type.
    fn check_title(&mut self, decls: &[&ast::TypeDecl]) {
        for t in decls {
            let Some(title) = &t.title else {
                continue;
            };
            let Some(info) = self
                .env
                .types
                .iter()
                .find(|x| x.key.app == self.env.app && x.key.name == t.name.name)
            else {
                continue;
            };
            let holds_text = |f: &FieldInfo| {
                matches!(f.ty, Ty::Text | Ty::RichText) && f.merge != MergeKind::Register
            };
            let why = match info.field(&title.field.name) {
                Some(field) if holds_text(field) => continue,
                Some(field) if matches!(field.ty, Ty::Text | Ty::RichText) => {
                    format!("`{}` merges as a register, a code or a label", field.name)
                }
                Some(field) => format!("`{}` is `{}`", field.name, field.ty),
                None => format!("no field of it is `{}`", title.field.name),
            };
            let fields: Vec<&str> = info
                .fields
                .iter()
                .filter(|f| holds_text(f))
                .map(|f| f.name.as_str())
                .collect();
            let hint = crate::diag::suggestion(&title.field.name, fields.iter().copied());
            let text_fields = match fields.as_slice() {
                [] => String::new(),
                fields => format!("; its text fields are: {}", fields.join(", ")),
            };
            self.err(
                "E140",
                title.field.span,
                format!(
                    "`{}` says `{}` names its records, and {why}; a record is named by a field that holds text{hint}{text_fields}",
                    t.name.name, title.field.name
                ),
            );
        }
    }

    /// A group names fields of its own type, each once, two or more of them: what reads as one
    /// fact is more than one field, and a field is part of one fact.
    fn check_groups(&mut self, decls: &[&ast::TypeDecl]) {
        for t in decls {
            if t.groups.is_empty() {
                continue;
            }
            let Some(info) = self
                .env
                .types
                .iter()
                .find(|x| x.key.app == self.env.app && x.key.name == t.name.name)
                .cloned()
            else {
                continue;
            };
            let mut grouped: Vec<&str> = Vec::new();
            for group in &t.groups {
                if group.fields.len() < 2 {
                    self.err(
                        "E154",
                        group.span,
                        format!(
                            "the group `{}` holds one field; a group is two or more fields that read as one fact",
                            group.name.name
                        ),
                    );
                }
                if info.field(&group.name.name).is_some() {
                    self.err(
                        "E154",
                        group.name.span,
                        format!(
                            "`{}` is a field of `{}` already; a group is named by a word of its own",
                            group.name.name, t.name.name
                        ),
                    );
                }
                for field in &group.fields {
                    if info.field(&field.name).is_none() {
                        let hint = crate::diag::suggestion(
                            &field.name,
                            info.fields.iter().map(|f| f.name.as_str()),
                        );
                        self.err(
                            "E154",
                            field.span,
                            format!(
                                "no field of `{}` is `{}`{hint}; its fields are: {}",
                                t.name.name,
                                field.name,
                                info.field_names()
                            ),
                        );
                    } else if grouped.contains(&field.name.as_str()) {
                        self.err(
                            "E154",
                            field.span,
                            format!(
                                "`{}` is in another group already; a field is part of one fact",
                                field.name
                            ),
                        );
                    } else {
                        grouped.push(field.name.as_str());
                    }
                }
            }
        }
    }

    /// A type that says what it is called while its title is empty has a title to empty: one text
    /// field a record of it is named by. The words hold some.
    fn check_untitled(&mut self, decls: &[&ast::TypeDecl]) {
        for t in decls {
            let Some(untitled) = &t.untitled else {
                continue;
            };
            let named = self
                .env
                .types
                .iter()
                .find(|x| x.key.app == self.env.app && x.key.name == t.name.name)
                .is_none_or(|info| t.title.is_some() || info.name_field().is_some());
            if untitled.words.trim().is_empty() {
                self.err(
                    "E139",
                    untitled.span,
                    format!(
                        "`{}` says what it is called while its title is empty, and these words are only space; write them: `(untitled: \"Untitled\")`",
                        t.name.name
                    ),
                );
            }
            if !named {
                self.err(
                    "E139",
                    untitled.span,
                    format!(
                        "`{}` has no text field, so nothing of it is its title and it is never untitled; give it one (`title: Text`), say which field names it (`title: <field>`), or leave `untitled:` off",
                        t.name.name
                    ),
                );
            }
        }
    }

    /// A type that says who reads its records names fields it has: a `Bool` its author hands the
    /// record to every member by (`readers: author until sent`), or a `Set<Actor>` of the members
    /// who read it (`readers: members`).
    fn check_readers(&mut self, decls: &[&ast::TypeDecl]) {
        use crate::meta::ReaderRule;
        for t in decls {
            let Some(readers) = &t.readers else { continue };
            let (field, wanted, ty) = match &readers.rule {
                ReaderRule::Author { until: None, .. } | ReaderRule::AuthorAnd { .. } => continue,
                ReaderRule::Author {
                    until: Some(field), ..
                } => (field, "a `Bool`", Ty::Bool),
                ReaderRule::Field { field } => {
                    (field, "a `Set<Actor>`", Ty::Set(Box::new(Ty::Actor)))
                }
            };
            let held = self
                .env
                .types
                .iter()
                .find(|x| x.key.app == self.env.app && x.key.name == t.name.name)
                .and_then(|info| info.field(field))
                .map(|f| f.ty.clone());
            if held.as_ref() != Some(&ty) {
                self.err(
                    "E144",
                    readers.span,
                    format!(
                        "`{}` is read by its `author`, by its `author and` a role, or by the members a `Set<Actor>` field names; `{field}` is to be {wanted} field of it",
                        t.name.name
                    ),
                );
            }
        }
    }

    /// A record a field holds (a field of a record type with no default, which starts as a
    /// record of its own) lives in its holder's document and is read by whoever reads the holder,
    /// so its type names no readers of its own. A collection's items are placed by their own
    /// rule, so a type kept in a collection may name its readers.
    fn check_held_readers(&mut self, decls: &[&ast::TypeDecl]) {
        let mut refused = Vec::new();
        for t in decls {
            let Some(info) = self
                .env
                .types
                .iter()
                .find(|x| x.key.app == self.env.app && x.key.name == t.name.name)
            else {
                continue;
            };
            for f in t.fields.iter().filter(|f| f.default.is_none()) {
                let Some(Ty::Record(key)) = info.field(&f.name.name).map(|field| &field.ty) else {
                    continue;
                };
                if crate::host::is_value(key) || *key == crate::resource_key() {
                    continue;
                }
                let reads = self
                    .env
                    .types
                    .iter()
                    .any(|held| held.key == *key && held.readers.is_some());
                if reads {
                    refused.push((
                        f.span,
                        format!(
                            "`{}.{}` holds a `{}` of its own, which is read by whoever reads its `{}`; a held record names no readers, so drop `readers:` from `{}` or keep it in a collection",
                            t.name.name, f.name.name, key.name, t.name.name, key.name
                        ),
                    ));
                }
            }
        }
        for (span, message) in refused {
            self.err("E145", span, message);
        }
    }

    /// Each type with an origin names a kind the platform has, and declares the kind's fields with
    /// the kind's types (`crate::origin`).
    fn check_origins(&mut self, decls: &[&ast::TypeDecl]) {
        for t in decls {
            let Some(origin) = &t.origin else {
                continue;
            };
            let Some(kind) = crate::origin::kind(&origin.name) else {
                self.err(
                    "E112",
                    origin.span,
                    format!(
                        "no outside service has the kind `{}`; the kinds are: {}",
                        origin.name,
                        crate::origin::kind_names()
                    ),
                );
                continue;
            };
            let Some(info) = self
                .env
                .types
                .iter()
                .find(|x| x.key.app == self.env.app && x.key.name == t.name.name)
                .cloned()
            else {
                continue;
            };
            for f in &t.fields {
                let Some(want) = kind.field(&f.name.name) else {
                    continue;
                };
                let Some(have) = info.fields.iter().find(|x| x.name == f.name.name) else {
                    continue;
                };
                if !self.origin_type_fits(&have.ty, want.ty) {
                    let shown = have.ty.meta_text(&self.env.app);
                    self.err(
                        "E112",
                        f.name.span,
                        format!(
                            "`{}` of `{}` is the service's `{}`, a {}; it is declared {shown}",
                            f.name.name, kind.name, want.name, want.ty
                        ),
                    );
                }
            }
        }
    }

    fn origin_type_fits(&self, have: &Ty, want: &str) -> bool {
        if let Some(inner) = want
            .strip_prefix("Collection<")
            .and_then(|r| r.strip_suffix('>'))
        {
            return match have {
                Ty::Collection(item) => match item.as_ref() {
                    Ty::Record(key) => self
                        .env
                        .type_info(key)
                        .is_some_and(|t| t.origin.as_deref() == Some(inner)),
                    _ => false,
                },
                _ => false,
            };
        }
        // An option of a value a service keeps: a day or a count, or another of its kinds
        // (`Option<Date>`, `Option<caldav.event>`).
        if let Some(inner) = want
            .strip_prefix("Option<")
            .and_then(|r| r.strip_suffix('>'))
        {
            return match have {
                Ty::Option(item) => self.origin_type_fits(item, inner),
                _ => false,
            };
        }
        match want {
            "Text" => *have == Ty::Text,
            "Bool" => *have == Ty::Bool,
            "Int" => *have == Ty::Int,
            "Time" => *have == Ty::Time,
            "Date" => *have == Ty::Date,
            "Set<Text>" => *have == Ty::Set(Box::new(Ty::Text)),
            "List<File>" => *have == Ty::List(Box::new(Ty::File)),
            // A list of the service's own words, such as an artist's kinds of music.
            "List<Text>" => *have == Ty::List(Box::new(Ty::Text)),
            // A reference to one of the service's other kinds (`caldav.calendar`, reached
            // from `Option<caldav.calendar>` above): a record that comes from that kind.
            kind => match have {
                Ty::Record(key) => self
                    .env
                    .type_info(key)
                    .is_some_and(|t| t.origin.as_deref() == Some(kind)),
                _ => false,
            },
        }
    }

    fn enum_decl(&mut self, e: &ast::EnumDecl, lock: &IdsLock) {
        let name = &e.name.name;
        let mut variants: Vec<VariantInfo> = Vec::new();
        if e.variants.is_empty() {
            self.err(
                "E013",
                e.name.span,
                format!("the enum `{name}` has no variants; write `enum {name} {{ a, b }}`"),
            );
        }
        for v in &e.variants {
            if variants.iter().any(|x| x.name == v.name.name) {
                self.err(
                    "E012",
                    v.name.span,
                    format!("`{name}` already has a variant `{}`", v.name.name),
                );
                continue;
            }
            if !name_case_ok(&v.name.name, false) {
                self.err(
                    "E016",
                    v.name.span,
                    format!(
                        "variant names start with a lowercase letter; rename `{}`",
                        v.name.name
                    ),
                );
            }
            if let Some(first) = v.fields.first() {
                let case = &v.name.name;
                let upper: String = case
                    .chars()
                    .next()
                    .map(|c| c.to_uppercase().chain(case.chars().skip(1)).collect())
                    .unwrap_or_default();
                self.err(
                    "E110",
                    first.name.span,
                    format!(
                        "an enum's cases are plain names; a case that holds data is a type of its own, and a union of the types takes any of them: `type {upper} {{ ... }}`, then `type {name} = {upper} | ...`, matched as `match x {{ v: {upper} => ..., }}`"
                    ),
                );
            }
            let mut fields: Vec<FieldInfo> = Vec::new();
            for p in &v.fields {
                if let Some(d) = &p.default {
                    self.err("E028", d.span, format!("`.{}` is a variant's field, which takes no default; only an action's parameter does", p.name.name));
                }
                if p.label.is_some() {
                    self.err("E057", p.name.span, format!("`.{}` is a variant's field, and a value nothing gives: only an action's parameter says what a person reads where they give it", p.name.name));
                }
                if fields.iter().any(|x| x.name == p.name.name) {
                    self.err(
                        "E012",
                        p.name.span,
                        format!("`.{}` already has a field `{}`", v.name.name, p.name.name),
                    );
                    continue;
                }
                let ty = self.resolve_type(&p.ty, false);
                if matches!(ty, Ty::Action | Ty::View) {
                    self.err(
                        "E023",
                        p.ty.span,
                        format!(
                            "a variant's field cannot hold `{ty}`: enum values are stored state"
                        ),
                    );
                }
                fields.push(FieldInfo {
                    name: p.name.name.clone(),
                    id: id_of(lock, &format!("{name}.{}.{}", v.name.name, p.name.name)),
                    ty,
                    merge: MergeKind::Register,
                    secret: false,
                    readonly: false,
                    label: p.label.clone(),
                    changed: None,
                    doc: String::new(),
                    default: None,
                });
            }
            let doc = v.doc.join("\n");
            let (icon, tone) = self.variant_options(v);
            variants.push(VariantInfo {
                name: v.name.name.clone(),
                id: id_of(lock, &format!("{name}.{}", v.name.name)),
                label: variant_label(&v.name.name, &doc),
                icon,
                tone,
                doc,
                fields,
            });
        }
        let app = self.env.app.clone();
        self.env.to_mut().enums.push(EnumInfo {
            key: TypeKey {
                app,
                name: name.clone(),
            },
            id: id_of(lock, name),
            doc: e.doc.join("\n"),
            variants,
        });
    }

    /// A variant's options: `(icon: .x)`, what a control shows beside its label, and `(tone: .x)`.
    fn variant_options(&mut self, v: &ast::VariantDecl) -> (Option<String>, Option<String>) {
        let mut icon = None;
        let mut tone = None;
        let mut icons = false;
        let mut tones = false;
        for opt in &v.opts {
            let case = match &opt.value.kind {
                ExprKind::Variant { name, args: None } => Some(name),
                _ => None,
            };
            match (opt.name.name.as_str(), case) {
                ("icon", _) if icons => self.err("E090", opt.name.span, "`icon:` is given twice"),
                ("icon", Some(name)) => {
                    icons = true;
                    icon = self.icon(name);
                }
                ("icon", None) => self.err(
                    "E090",
                    opt.value.span,
                    "`icon:` takes an icon written with a dot, such as `icon: .pin`",
                ),
                ("tone", _) if tones => self.err("E090", opt.name.span, "`tone:` is given twice"),
                ("tone", Some(name)) => {
                    tones = true;
                    tone = self.tone(name);
                }
                ("tone", None) => self.err(
                    "E090",
                    opt.value.span,
                    "`tone:` takes a tone written with a dot, such as `tone: .warning`",
                ),
                (other, _) => self.err(
                    "E090",
                    opt.name.span,
                    format!("a variant takes the options `icon:` and `tone:`; `{other}:` is not one. Its label is its doc comment's first line"),
                ),
            }
        }
        (icon, tone)
    }

    /// A variant's tone, one of the toolkit's `ui.Tone` cases: a theme role, not a colour.
    fn tone(&mut self, name: &ast::Ident) -> Option<String> {
        const TONES: [&str; 5] = ["neutral", "success", "warning", "danger", "info"];
        if let Some(tone) = TONES.iter().find(|tone| **tone == name.name) {
            return Some((*tone).to_owned());
        }
        self.err(
            "E090",
            name.span,
            format!(
                "`{}` is not a tone; the tones are {}, theme roles a control reads a mark in rather than colours",
                name.name,
                TONES.join(", ")
            ),
        );
        None
    }

    fn field(&mut self, owner: &str, f: &ast::FieldDecl, lock: &IdsLock) -> FieldInfo {
        let ty = self.resolve_type(&f.ty, true);
        if crate::types::holds_json(&ty) {
            self.err("E023", f.ty.span, format!("a field cannot hold `{ty}`: a JSON document is replaced whole on every device, and views, search and agents cannot read inside it; declare the record's fields as types, and read the document into them where it arrives"));
        } else if crate::types::is_transient(&ty) {
            self.err("E023", f.ty.span, format!("a field cannot hold `{ty}`: it is not stored state; fields hold scalars, Text, RichText, Bytes, records, enums, List, Option, Set, Map and Collection"));
        } else if ty == Ty::Duration {
            self.err("E023", f.ty.span, "a field cannot hold a `Duration`: a stored length of time keeps the number the app measures it in (`Int`), and `Duration(n)` reads it as one where a moment moves by it".to_string());
        }
        let merge = self.merge(&ty, f.merge.as_ref(), &f.name.name);
        let default = match &f.default {
            Some(d) => self.default_value(&ty, d),
            None => self.implicit_default(&ty, f),
        };
        if f.secret
            && f.changed
                .as_ref()
                .is_some_and(crate::meta::ChangedWords::read_value)
        {
            self.err(
                "E090",
                f.span,
                format!("`{}` is secret: history says that it changed and never its value, so its `changed:` words cannot read `{{before}}` or `{{after}}`", f.name.name),
            );
        }
        FieldInfo {
            name: f.name.name.clone(),
            id: id_of(lock, &format!("{owner}.{}", f.name.name)),
            ty,
            merge,
            secret: f.secret,
            readonly: f.readonly,
            label: f.label.clone(),
            changed: f.changed.clone(),
            doc: f.doc.join("\n"),
            default,
        }
    }

    /// The merge kind of a field: `Int` and `Float` are registers unless declared `merge counter`;
    /// `Text` merges as text unless declared `merge register`; sets, maps and collections merge per
    /// element; every other value is a register.
    fn merge(&mut self, ty: &Ty, spec: Option<&MergeSpec>, field: &str) -> MergeKind {
        let (default, allowed): (MergeKind, &[MergeKind]) = match ty {
            Ty::Int | Ty::Float => (
                MergeKind::Register,
                &[MergeKind::Register, MergeKind::Counter],
            ),
            Ty::Text => (MergeKind::Text, &[MergeKind::Text, MergeKind::Register]),
            Ty::RichText => (MergeKind::Text, &[MergeKind::Text]),
            Ty::Set(_) | Ty::Map(_) | Ty::Collection(_) => (MergeKind::Structural, &[]),
            _ => (MergeKind::Register, &[MergeKind::Register]),
        };
        let Some(spec) = spec else { return default };
        if allowed.contains(&spec.kind) {
            return spec.kind;
        }
        let options = if allowed.is_empty() {
            "containers merge structurally and take no merge kind".to_string()
        } else {
            format!(
                "`{field}` can be {}",
                allowed
                    .iter()
                    .map(|m| format!("`{}`", m.name()))
                    .collect::<Vec<_>>()
                    .join(" or ")
            )
        };
        self.err(
            "E032",
            spec.span,
            format!(
                "`merge {}` does not apply to a field of type {ty}: {options}",
                spec.kind.name()
            ),
        );
        default
    }

    /// An enum field without a default starts as the enum's first variant, which must then carry no
    /// payload.
    fn implicit_default(&mut self, ty: &Ty, f: &ast::FieldDecl) -> Option<serde_json::Value> {
        let Ty::Enum(key) = ty else { return None };
        let info = self.env.enum_info(key)?;
        let first = info.variants.first()?;
        if first.fields.is_empty() {
            return Some(enum_json(&info.id, &first.id, &serde_json::Map::new()));
        }
        let msg = format!(
            "the field `{}` needs a default: its enum's first variant `.{}` carries a payload; write `{}: {} = .<variant>`",
            f.name.name, first.name, f.name.name, key.name
        );
        self.err("E019", f.name.span, msg);
        None
    }

    fn variant_default(
        &mut self,
        ty: &Ty,
        name: &ast::Ident,
        args: Option<&Vec<ast::Arg>>,
        span: Span,
    ) -> Option<serde_json::Value> {
        match ty {
            Ty::Option(_) if name.name == "none" && args.is_none() => Some(serde_json::Value::Null),
            Ty::Enum(key) => {
                let info = self.env.enum_info(key)?.clone();
                let Some(v) = info.variant(&name.name) else {
                    self.err(
                        "E036",
                        name.span,
                        format!(
                            "`{}` has no variant `.{}`; its variants: {}",
                            key.name,
                            name.name,
                            info.variant_names()
                        ),
                    );
                    return None;
                };
                let mut fields = serde_json::Map::new();
                let given = args.map_or(&[][..], Vec::as_slice);
                if given.len() != v.fields.len() {
                    self.err(
                        "E022",
                        span,
                        format!(
                            "`.{}` has {} payload field(s): {}",
                            v.name,
                            v.fields.len(),
                            v.fields
                                .iter()
                                .map(|f| f.name.as_str())
                                .collect::<Vec<_>>()
                                .join(", ")
                        ),
                    );
                    return None;
                }
                for (i, a) in given.iter().enumerate() {
                    let f = match &a.name {
                        Some(n) => v.fields.iter().find(|f| f.name == n.name),
                        None => v.fields.get(i),
                    }?;
                    let value = self.default_value(&f.ty, &a.value)?;
                    fields.insert(f.id.clone(), value);
                }
                Some(enum_json(&info.id, &v.id, &fields))
            }
            _ => {
                self.err(
                    "E020",
                    span,
                    format!("the default is a variant but the field has type {ty}"),
                );
                None
            }
        }
    }

    fn default_value(&mut self, ty: &Ty, e: &Expr) -> Option<serde_json::Value> {
        fn lit(e: &Expr) -> Option<(Option<Ty>, serde_json::Value)> {
            match &e.kind {
                ExprKind::Int(v) => Some((Some(Ty::Int), serde_json::json!(v))),
                ExprKind::Float(v) => Some((Some(Ty::Float), serde_json::json!(v))),
                ExprKind::Bool(v) => Some((Some(Ty::Bool), serde_json::json!(v))),
                ExprKind::Str(parts) => {
                    let mut s = String::new();
                    for p in parts {
                        match p {
                            ast::StrPart::Lit(t) => s.push_str(t),
                            ast::StrPart::Interp(_) => return None,
                        }
                    }
                    Some((Some(Ty::Text), serde_json::Value::String(s)))
                }
                ExprKind::Unary {
                    op: UnOp::Neg,
                    operand,
                } => match lit(operand)? {
                    (Some(Ty::Int), serde_json::Value::Number(n)) => {
                        Some((Some(Ty::Int), serde_json::json!(-n.as_i64()?)))
                    }
                    (Some(Ty::Float), serde_json::Value::Number(n)) => {
                        Some((Some(Ty::Float), serde_json::json!(-n.as_f64()?)))
                    }
                    _ => None,
                },
                _ => None,
            }
        }
        if let ExprKind::Variant { name, args } = &e.kind {
            return self.variant_default(ty, name, args.as_ref(), e.span);
        }
        if let ExprKind::Call { callee, args, .. } = &e.kind
            && let ExprKind::Ident(kind) = &callee.kind
            && matches!(kind.as_str(), "Date" | "Time")
            && !self.declares(kind)
        {
            return match date_value(kind, args) {
                Ok((lt, text)) if lt.same(ty) => Some(serde_json::Value::String(text)),
                Ok((lt, _)) => {
                    self.err(
                        "E020",
                        e.span,
                        format!("the default is {lt} but the field has type {ty}"),
                    );
                    None
                }
                Err(msg) => {
                    self.err("E099", e.span, msg);
                    None
                }
            };
        }
        if let Some(args) = std_identifier_call(e) {
            return match std_identifier_value(args) {
                Ok(text) if ty.same(&Ty::Identifier) => Some(serde_json::Value::String(text)),
                Ok(_) => {
                    self.err(
                        "E020",
                        e.span,
                        format!("the default is std.Identifier but the field has type {ty}"),
                    );
                    None
                }
                Err(msg) => {
                    self.err("E099", e.span, msg);
                    None
                }
            };
        }
        let Some((lt, value)) = lit(e) else {
            self.err(
                "E019",
                e.span,
                "a field default must be a literal: a number, a string, true, false, or a variant such as `.none`",
            );
            return None;
        };
        let ok = match (&lt, ty) {
            (None, _) => false,
            (Some(t), want) => t.same(want),
        };
        if !ok {
            let found = lt.map_or_else(|| "?".to_string(), |t| t.to_string());
            self.err(
                "E020",
                e.span,
                format!("the default is {found} but the field has type {ty}"),
            );
            return None;
        }
        Some(value)
    }

    /// Resolves a written type. Set, Map and Collection are only valid as field types.
    pub fn resolve_type(&mut self, te: &TypeExpr, field_position: bool) -> Ty {
        match &te.kind {
            TypeExprKind::Tuple(items) if items.is_empty() => Ty::Unit,
            TypeExprKind::Tuple(items) => {
                let tys = items.iter().map(|t| self.resolve_type(t, false)).collect();
                Ty::Tuple(tys)
            }
            TypeExprKind::Generic(name, args) if name.name == "Result" => {
                let [ok, err] = args.as_slice() else {
                    self.err(
                        "E013",
                        te.span,
                        "`Result` takes two type arguments, written `Result<T, E>`",
                    );
                    return Ty::Error;
                };
                let ok = self.resolve_type(ok, false);
                let err = self.resolve_type(err, false);
                Ty::Result(Box::new(ok), Box::new(err))
            }
            TypeExprKind::Generic(name, args) => {
                if args.len() != 1 {
                    self.err(
                        "E013",
                        te.span,
                        format!(
                            "`{}` takes one type argument, written `{}<T>`",
                            name.name, name.name
                        ),
                    );
                    return Ty::Error;
                }
                // A field's map may hold a set per key (`Map<Set<Actor>>`): stored element by
                // element, so it is a field's container too.
                let set_per_key = field_position
                    && name.name == "Map"
                    && args.first().is_some_and(|a| {
                        matches!(&a.kind, TypeExprKind::Generic(inner, _) if inner.name == "Set")
                    });
                let inner = args
                    .first()
                    .map_or(Ty::Error, |a| self.resolve_type(a, set_per_key));
                if name.name == "Filter" {
                    return match inner {
                        Ty::Record(key) if field_position => {
                            self.err("E023", te.span, format!("`Filter<{}>` is a value code holds and a query takes, not a stored field's type", key.name));
                            Ty::Error
                        }
                        Ty::Record(key) => Ty::Filter(key),
                        Ty::Error => Ty::Error,
                        other => {
                            let t = other.display(&self.env.app);
                            self.err("E013", te.span, format!("`Filter<T>` is the filters of a type's items; `{t}` is no resource type"));
                            Ty::Error
                        }
                    };
                }
                if name.name == "Sort" {
                    return match inner {
                        Ty::Record(key) if field_position => {
                            self.err("E023", te.span, format!("`Sort<{}>` is a value code holds and a window offers, not a stored field's type", key.name));
                            Ty::Error
                        }
                        Ty::Record(key) => Ty::Sort(key),
                        Ty::Error => Ty::Error,
                        other => {
                            let t = other.display(&self.env.app);
                            self.err("E013", te.span, format!("`Sort<T>` is an order by a field of a type's items; `{t}` is no resource type"));
                            Ty::Error
                        }
                    };
                }
                let boxed = Box::new(inner);
                let ty = match name.name.as_str() {
                    "List" => Ty::List(boxed),
                    "Option" => Ty::Option(boxed),
                    "Set" => Ty::Set(boxed),
                    "Map" => Ty::Map(boxed),
                    _ => Ty::Collection(boxed),
                };
                // A map is a value the code fills as it runs (`Map<Text>()`), as a list is one: the
                // sets and collections a store keeps are fields.
                if ty.is_container() && !field_position && !matches!(ty, Ty::Map(_)) {
                    self.err("E023", te.span, format!("`{}` can only be the type of a field or of a view's parameter; use `List<T>` for values you pass around", name.name));
                    return Ty::Error;
                }
                ty
            }
            TypeExprKind::Named(path) => self.named_type(path, te.span),
            TypeExprKind::Union(cases) => self.union_type(cases),
            TypeExprKind::Fn(..) => {
                self.err("E013", te.span, "a function type `(T) -> R` is the type of a parameter of a view only: such a view is expanded where it is called");
                Ty::Error
            }
        }
    }

    fn alias_type(&mut self, name: &str, te: &TypeExpr) -> Ty {
        if self.resolving.iter().any(|n| n == name) {
            self.err(
                "E013",
                te.span,
                format!("`{name}` names itself; a type alias names another type"),
            );
            return Ty::Error;
        }
        self.resolving.push(name.to_owned());
        let ty = self.resolve_type(te, false);
        self.resolving.pop();
        ty
    }

    /// `A | B`: a resource of any of the cases, each a resource type.
    fn union_type(&mut self, cases: &[TypeExpr]) -> Ty {
        let mut keys: Vec<TypeKey> = Vec::new();
        for case in cases {
            match self.resolve_type(case, false) {
                Ty::Record(key) => keys.push(key),
                Ty::Union(more) => keys.extend(more),
                Ty::Error => return Ty::Error,
                other => {
                    let t = other.display(&self.env.app);
                    self.err("E109", case.span, format!("a union's cases are resource types, and {t} is not one; for named cases without data declare an `enum`"));
                    return Ty::Error;
                }
            }
        }
        keys.sort();
        keys.dedup();
        match keys.as_slice() {
            [one] => Ty::Record(one.clone()),
            _ => Ty::Union(keys),
        }
    }

    /// Whether the package declares a type, enum or alias called `name`, which shadows the type the
    /// language provides of that name.
    fn declares(&self, name: &str) -> bool {
        self.own_types.contains(name)
            || self.own_enums.contains(name)
            || self.own_aliases.contains_key(name)
    }

    fn named_type(&mut self, path: &[ast::Ident], span: Span) -> Ty {
        let dotted: Vec<&str> = path.iter().map(|i| i.name.as_str()).collect();
        if let [single] = dotted.as_slice() {
            if self.own_types.contains(*single) {
                return Ty::Record(TypeKey {
                    app: self.env.app.clone(),
                    name: (*single).to_string(),
                });
            }
            if self.own_enums.contains(*single) {
                return Ty::Enum(TypeKey {
                    app: self.env.app.clone(),
                    name: (*single).to_string(),
                });
            }
            if let Some(te) = self.own_aliases.get(*single).cloned() {
                return self.alias_type(single, &te);
            }
            if let Some(ty) = crate::types::language_type(single) {
                return ty;
            }
            let app = &self.env.app;
            if let Some((_, ty)) = self
                .env
                .aliases
                .iter()
                .find(|(k, _)| k.app == *app && k.name == *single)
            {
                return ty.clone();
            }
            let mut known: Vec<String> = self
                .own_types
                .iter()
                .chain(self.own_enums.iter())
                .cloned()
                .collect();
            known.sort();
            let known = if known.is_empty() {
                "this module declares none".to_string()
            } else {
                known.join(", ")
            };
            let held = if *single == "Identifier" {
                format!("; the standard library has `std.{single}`")
            } else {
                String::new()
            };
            self.err(
                "E013",
                span,
                format!(
                    "unknown type `{single}`; types here: {} and {known}{held}",
                    crate::types::LANGUAGE_TYPE_NAMES.join(", ")
                ),
            );
            return Ty::Error;
        }
        if let Some(ty) = crate::types::named(&dotted) {
            return ty;
        }
        let (prefix, name) = dotted.split_at(dotted.len().saturating_sub(1));
        let prefix = prefix.join(".");
        let name = name.first().copied().unwrap_or("");
        let Some(import) = self.env.find_import_for(self.ns.as_deref(), &prefix) else {
            if let Some(app) = self.env.missing_template_dep(self.ns.as_deref(), &prefix) {
                let ns = self.ns.clone().unwrap_or_default();
                self.err("E013", span, format!("`{prefix}` is `{app}` as `{ns}` names it, and this build was given no `{app}`: a `template view` reads its own package's `use`s wherever it expands, so `{app}` compiles beside `{ns}`"));
                return Ty::Error;
            }
            self.err("E013", span, format!("unknown type `{}`: `{prefix}` is not an imported package; add `use <app id> as {prefix}`", dotted.join(".")));
            return Ty::Error;
        };
        // The library declares no types: what it names under `std.` are the language's own.
        if import.app == crate::stdlib::APP {
            self.err("E013", span, format!("the standard library declares no type `{name}`; `std.` names the language's own ones, such as `std.Identifier`, `std.RichText` and `std.Text`"));
            return Ty::Error;
        }
        let key = TypeKey {
            app: import.app.clone(),
            name: name.to_string(),
        };
        if self.env.enum_info(&key).is_some() {
            return Ty::Enum(key);
        }
        if let Some((_, ty)) = self.env.aliases.iter().find(|(k, _)| *k == key) {
            return ty.clone();
        }
        if self.env.type_info(&key).is_none() {
            let names: Vec<&str> = self
                .env
                .types
                .iter()
                .map(|t| &t.key)
                .chain(self.env.enums.iter().map(|e| &e.key))
                .filter(|k| k.app == key.app)
                .map(|k| k.name.as_str())
                .collect();
            self.err(
                "E013",
                span,
                format!(
                    "package `{prefix}` has no type `{name}`; its types: {}",
                    names.join(", ")
                ),
            );
            return Ty::Error;
        }
        Ty::Record(key)
    }

    /// Checks what a parameter says of itself after its type: a place a view supplies (`above:
    /// Option<Task> (above)`, only an action's, each optional and with no default) or its label
    /// (`saved: Bool (label: "On the Watch later list")`, only where a person gives it).
    fn supplied(&mut self, written: &[ast::Param], params: &[ParamInfo], kind: CKind, _span: Span) {
        let mut in_run = true;
        for (i, p) in written.iter().enumerate() {
            let Some(place) = &p.place else {
                if i > 0 {
                    in_run = false;
                }
                self.label(p, kind);
                continue;
            };
            if kind != CKind::Action {
                self.err("E052", p.name.span, format!("`{}` is a parameter of the {}; only an action takes a place a view supplies (`(above)`)", p.name.name, kind.word()));
                continue;
            }
            if i == 0 {
                self.err("E053", place.span, format!("`{}` is a place a view supplies: it follows the action's target directly, as `{}: Option<T> (above)`", p.name.name, p.name.name));
                continue;
            }
            if place.name != "above" {
                self.err("E054", place.span, format!("`{}` names no place a view supplies; the one there is is `above`, the item just above the one the action is offered on", place.name));
                continue;
            }
            if !in_run {
                self.err("E053", place.span, format!("`{}` is a place a view supplies: it follows the action's target directly, as `{}: Option<T> (above)`", p.name.name, p.name.name));
                continue;
            }
            if !matches!(params.get(i).map(|p| &p.ty), Some(Ty::Option(_))) {
                self.err("E055", p.ty.span, format!("`{}` is a place a view supplies, so it is `Option<…>`: a view may have nothing above the item it offers the action on", p.name.name));
            }
            if let Some(default) = &p.default {
                self.err("E056", default.span, format!("`{}` is a place a view supplies: no caller gives it, so it takes no default", p.name.name));
            }
        }
    }

    /// A parameter's label is what a person reads where they give it, so only an action's parameters
    /// write one, and it is the words as they read it, never its name again.
    fn label(&mut self, p: &ast::Param, kind: CKind) {
        let Some(label) = &p.label else { return };
        if kind != CKind::Action {
            self.err("E057", p.name.span, format!("`{}` is a parameter of the {}; a label says what a person gives, and only an action's parameters are given to one", p.name.name, kind.word()));
            return;
        }
        if label.trim().is_empty() {
            self.err("E057", p.name.span, format!("`{}` has an empty label; say what the parameter holds as the person reads it, as `label: \"On the Watch later list\"`, or leave it out and let its name read", p.name.name));
        }
    }

    /// The parameters of a callable. A view's may be a collection, a set or a map, as a field is: a
    /// view is handed it live. An action's one `Text` parameter is the one an entry fills
    /// (`crate::entry`).
    fn params(&mut self, params: &[ast::Param], view: bool, action: bool) -> Vec<ParamInfo> {
        let mut out: Vec<ParamInfo> = Vec::new();
        for p in params {
            if out.iter().any(|x| x.name == p.name.name) {
                self.err(
                    "E012",
                    p.name.span,
                    format!("the parameter `{}` is declared twice", p.name.name),
                );
                continue;
            }
            let ty = self.resolve_type(&p.ty, view);
            if p.secret {
                if !action {
                    self.err("E057", p.name.span, format!("`{}` is a parameter of the {}; only an action's parameter is a secret, handed over once and kept nowhere", p.name.name, if view { "view" } else { "function" }));
                } else if !matches!(ty, Ty::Text | Ty::RichText | Ty::Identifier) {
                    self.err(
                        "E057",
                        p.name.span,
                        format!(
                            "`{}` is a secret, and a secret is text: give it `Text`, not `{}`",
                            p.name.name,
                            ty.display(&self.env.app)
                        ),
                    );
                }
            }
            out.push(ParamInfo {
                name: p.name.name.clone(),
                ty,
                default: None,
                place: action && p.place.is_some(),
                label: if action { p.label.clone() } else { None },
                entry: false,
                secret: action && p.secret,
            });
        }
        if action {
            let mut texts = out.iter_mut().filter(|p| p.ty == Ty::Text && !p.secret);
            if let (Some(one), None) = (texts.next(), texts.next()) {
                one.entry = true;
            }
        }
        out
    }

    fn callables(&mut self, module: &ast::Module, lock: &IdsLock) {
        let mut func = 0usize;
        // The presentation views of actions, which get functions after every declared one.
        let mut presents: Vec<(String, ParamInfo)> = Vec::new();
        // The defaults of action parameters: the callable's index, the parameter's and what the
        // default is written as.
        let mut defaults: Vec<(usize, usize, &ast::Expr)> = Vec::new();
        for item in &module.items {
            if let Item::Scenario(sc) = item {
                let index = func;
                func += 1;
                self.scenario(sc, lock, index);
                continue;
            }
            if let Item::View(v) = item
                && crate::checker::is_template(v)
            {
                self.template(v, lock);
                continue;
            }
            // An action's key in the ids lock: its name on the resource type it takes first, or its
            // bare name when it takes none.
            let key = match item {
                Item::Action(a) => crate::ids::action_key(module, a),
                _ => String::new(),
            };
            let (kind, name, params, result) = match item {
                Item::Action(a) => (CKind::Action, &a.name, &a.params, a.result.as_ref()),
                Item::View(v) => (CKind::View, &v.name, &v.params, None),
                Item::Fn(f) => (CKind::Fn, &f.name, &f.params, Some(&f.result)),
                Item::Use(_)
                | Item::Type(_)
                | Item::Alias(_)
                | Item::Enum(_)
                | Item::Root(_)
                | Item::DefaultView(_)
                | Item::RowView(_)
                | Item::PlaceView(_)
                | Item::Views(_)
                | Item::Op(_)
                | Item::Scenario(_)
                | Item::Trigger(_) => continue,
            };
            let index = func;
            func += 1;
            if !name_case_ok(&name.name, false) {
                self.err("E016", name.span, format!("`{}` names a {}, which starts with a lowercase letter (uppercase is for types)", name.name, kind.word()));
            }
            // A view's name is a UI statement, where the built-in functions are not: a view is not
            // called in an expression, so it may be named after one: Today's is `today`.
            let taken = if kind == CKind::View {
                prims::prim(&name.name).is_some()
            } else {
                prims::BUILTINS.contains(&name.name.as_str())
            };
            if taken {
                self.err(
                    "E011",
                    name.span,
                    format!(
                        "`{}` is a built-in name; choose another name for this {}",
                        name.name,
                        kind.word()
                    ),
                );
            }
            let ast_params = params;
            let params = self.params(params, kind == CKind::View, kind == CKind::Action);
            // Two actions may share a name when each is offered on its own resource type: the
            // type is part of an action's name, so `join(n: WifiNetwork)` and
            // `join(s: SavedNetwork)` are two actions, a call choosing by its resource.
            let on_type = |params: &[ParamInfo]| match params.first().map(|p| &p.ty) {
                Some(Ty::Record(key)) => Some(key.clone()),
                _ => None,
            };
            let ours = on_type(&params);
            let clash = self.env.callables.iter().any(|c| {
                c.own
                    && c.access != Access::Scenario
                    && c.name == name.name
                    && !(kind == CKind::Action
                        && c.kind == CKind::Action
                        && ours.is_some()
                        && on_type(&c.params).is_some()
                        && on_type(&c.params) != ours)
            });
            if clash {
                self.err(
                    "E011",
                    name.span,
                    format!(
                        "`{}` is declared twice; actions, views and fns share one namespace, and \
                         two actions share a name only when each takes a resource of its own type first",
                        name.name
                    ),
                );
            }
            self.supplied(ast_params, &params, kind, name.span);
            if kind == CKind::Action {
                let at = self.env.callables.len();
                if let Item::Action(a) = item {
                    self.env.to_mut().actions.insert(a.node, at);
                }
                defaults.extend(
                    ast_params
                        .iter()
                        .enumerate()
                        .filter_map(|(i, p)| p.default.as_deref().map(|d| (at, i, d))),
                );
            } else {
                // A view that takes a default is a component ([`crate::checker::is_template`]) and
                // never reads as a callable here: what a call leaves out is filled where it
                // expands. A `fn`'s parameters take none.
                for p in ast_params {
                    if let Some(d) = &p.default {
                        self.err("E028", d.span, format!("`{}` is a parameter of the {} `{}`; a fn's parameters take no default", p.name.name, kind.word(), name.name));
                    }
                }
            }
            let result = match (kind, result) {
                (CKind::View, _) => Ty::View,
                (_, Some(t)) => self.resolve_type(t, false),
                (_, None) => Ty::Unit,
            };
            let present = match item {
                Item::Action(a) => {
                    let mut p = self.presentation(a, &params, &result);
                    if a.presents_state() {
                        match params.first() {
                            Some(target) => {
                                let key = crate::ids::present_key(&key);
                                p.view = Some(id_of(lock, &key));
                                presents.push((key, target.clone()));
                            }
                            None => self.err("E090", name.span, format!("`{}` presents a state of its target, its first parameter, and has none; take the resource first, or write `label:` and `icon:` as plain values", name.name)),
                        }
                    }
                    p
                }
                _ => Presentation::default(),
            };
            let uses = self.uses_of(item);
            let app = self.env.app.clone();
            self.env.to_mut().callables.push(Callable {
                kind,
                name: name.name.clone(),
                id: id_of(
                    lock,
                    if kind == CKind::Action {
                        &key
                    } else {
                        &name.name
                    },
                ),
                app,
                own: true,
                func: Some(index),
                params,
                result,
                class: None,
                uses,
                present,
                access: Access::Offered,
                capture_protected: matches!(
                    item,
                    Item::View(v) if v
                        .protect
                        .iter()
                        .any(|protect| protect.what.name == "capture")
                ),
            });
            if let Item::View(v) = item {
                self.anchors(v, lock);
                self.places(v, lock);
                self.states(v, lock);
            }
        }
        for (key, target) in presents {
            let app = self.env.app.clone();
            self.env.to_mut().callables.push(Callable {
                kind: CKind::View,
                id: id_of(lock, &key),
                name: key,
                app,
                own: true,
                func: Some(func),
                params: vec![target],
                result: Ty::View,
                class: None,
                uses: BTreeSet::new(),
                present: Presentation::default(),
                access: Access::Offered,
                capture_protected: false,
            });
            func += 1;
        }
        for (at, index, written) in defaults {
            let Some(callable) = self.env.to_mut().callables.get_mut(at) else {
                continue;
            };
            let Some(param) = callable.params.get_mut(index) else {
                continue;
            };
            param.default = Some(ParamDefault {
                export: default_export(&callable.id, &param.name),
                func: Some(func),
                text: crate::print::expr_source(written),
            });
            let action = callable.name.clone();
            let of = callable.func.unwrap_or_default();
            self.env.to_mut().defaults.push(DefaultFn {
                action,
                of,
                param: index,
                func,
            });
            func += 1;
        }
        self.one_primary(module);
        self.initial_actions(module);
        self.opened_actions(module);
    }

    /// A view of the module expanded where it is called: its name taken, its body checked at each
    /// call, its `state` declarations made the view's own state.
    fn template(&mut self, v: &ast::ViewDecl, lock: &IdsLock) {
        if self.env.own_callable(&v.name.name).is_some()
            || self.env.template(None, &v.name.name).is_some()
        {
            self.err(
                "E011",
                v.name.span,
                format!(
                    "`{}` is declared twice; actions, views and fns share one namespace",
                    v.name.name
                ),
            );
            return;
        }
        // Its anchors are the ids lock's like a view's: a caller that expands it shows them.
        self.anchors(v, lock);
        self.env.to_mut().templates.push(Template {
            ns: None,
            decl: v.clone(),
            id: Some(id_of(lock, &v.name.name)),
        });
    }

    /// A scenario's hidden action: no parameters, returning what it declares (the resource a window
    /// shows once the scenario is staged).
    fn scenario(&mut self, sc: &ast::ScenarioDecl, lock: &IdsLock, index: usize) {
        let name = &sc.name;
        if name.trim().is_empty() || name.trim() != name || name.contains(['=', '\n']) {
            self.err("E094", sc.name_span, "a scenario's name is a short phrase without `=`, line breaks or spaces at its ends, such as `scenario \"a week of notes\"`");
        }
        if self.env.scenario(name).is_some() {
            self.err(
                "E094",
                sc.name_span,
                format!(
                    "the scenario \"{name}\" is declared twice; give each scenario its own name"
                ),
            );
        }
        let result = match &sc.result {
            Some(t) => self.resolve_type(t, false),
            None => Ty::Unit,
        };
        let app = self.env.app.clone();
        self.env.to_mut().callables.push(Callable {
            kind: CKind::Action,
            name: name.clone(),
            id: id_of(lock, &crate::ids::scenario_key(name)),
            app,
            own: true,
            func: Some(index),
            params: Vec::new(),
            result,
            class: None,
            // Seed data runs where a developer runs it, and is never replayed: it reads any effect it
            // likes.
            uses: crate::effects::Effect::ALL.iter().copied().collect(),
            present: Presentation {
                label: name.clone(),
                ..Presentation::default()
            },
            access: Access::Scenario,
            capture_protected: false,
        });
    }

    /// One entry of an action's `takes:`: what the person types, in words (`"User name"`), or a
    /// secret no record keeps (`("Password", .secret)`).
    fn take(&mut self, item: &Expr) -> Option<crate::meta::TakeMeta> {
        let (label, secret) = match &item.kind {
            ExprKind::Tuple(parts) => match parts.as_slice() {
                [label, how] => match &how.kind {
                    ExprKind::Variant { name, args: None } if name.name == "secret" => {
                        (label, true)
                    }
                    _ => {
                        self.err(
                            "E090",
                            how.span,
                            "`takes:` marks a secret as `(\"Password\", .secret)`",
                        );
                        return None;
                    }
                },
                _ => (item, false),
            },
            _ => (item, false),
        };
        match plain_text(label) {
            Some(label) if !label.trim().is_empty() => {
                Some(crate::meta::TakeMeta { label, secret })
            }
            _ => {
                self.err(
                    "E090",
                    label.span,
                    "`takes:` names what the person types in words in quotes, without `{ }`: `\"User name\"`",
                );
                None
            }
        }
    }

    /// An action's label, icon and role, from its modifiers and its `(icon: ..., label: ...)`. A
    /// `label:` or `icon:` written as an `if` follows the target; the static one is its `else`
    /// branch's value, which a menu shows without evaluating anything.
    /// One entry of an action's `shows:`: a parameter (`body`), or a field of the record a
    /// parameter takes (`d.subject`), shown as text; or either with how it is shown,
    /// `(d.to, .addresses)`, `(d.body, .long)`, `(p.password, .secret)`.
    fn shown(&mut self, item: &Expr, params: &[ParamInfo]) -> Option<crate::meta::ShownMeta> {
        let (item, render) = match &item.kind {
            ExprKind::Tuple(parts) => match parts.as_slice() {
                [path, how] => match &how.kind {
                    ExprKind::Variant { name, args: None }
                        if crate::meta::SHOWN_AS.contains(&name.name.as_str()) =>
                    {
                        (path, Some(name.name.clone()))
                    }
                    _ => {
                        self.err(
                            "E090",
                            how.span,
                            "`shows:` shows an entry as `.text`, `.addresses`, `.long` or `.secret`: `(d.to, .addresses)`",
                        );
                        return None;
                    }
                },
                _ => (item, None),
            },
            _ => (item, None),
        };
        let render = render.filter(|how| how != "text");
        if let ExprKind::Call {
            callee,
            types,
            args,
        } = &item.kind
        {
            return self.shown_call(
                item,
                (callee.as_ref(), types.as_slice(), args.as_slice()),
                params,
                render,
            );
        }
        let (param, field) = match &item.kind {
            ExprKind::Ident(param) => (param.as_str(), None),
            ExprKind::Field { base, name } => match &base.kind {
                ExprKind::Ident(param) => (param.as_str(), Some(name)),
                _ => ("", Some(name)),
            },
            _ => ("", None),
        };
        let Some(info) = params.iter().find(|p| p.name == param) else {
            self.err(
                "E090",
                item.span,
                "`shows:` names a parameter of the action, a field of one, or a call of a fn of the app on parameters: `shows: [d.to, d.subject, invites(d.body)]`",
            );
            return None;
        };
        let Some(field) = field else {
            return Some(crate::meta::ShownMeta {
                param: info.name.clone(),
                field: None,
                render,
                call: None,
            });
        };
        let found = match &info.ty {
            Ty::Record(key) => self
                .env
                .type_info(key)
                .and_then(|t| t.field(&field.name))
                .map(|f| f.name.clone()),
            _ => None,
        };
        let Some(name) = found else {
            self.err(
                "E090",
                field.span,
                format!(
                    "`shows:` names a field of the record `{param}` takes; `{}` is not one",
                    field.name
                ),
            );
            return None;
        };
        Some(crate::meta::ShownMeta {
            param: info.name.clone(),
            field: Some(name),
            render,
            call: None,
        })
    }

    /// A `shows:` entry that calls a `fn` of the package on parameters of the action,
    /// `invites(text)`: what the person reads is what the function answers for the call's
    /// arguments. Its arguments are checked here; the function, which may be declared further
    /// down, once every callable is ([`Self::shown_calls`]).
    fn shown_call(
        &mut self,
        item: &Expr,
        (callee, types, args): (&Expr, &[TypeExpr], &[ast::Arg]),
        params: &[ParamInfo],
        render: Option<String>,
    ) -> Option<crate::meta::ShownMeta> {
        let ExprKind::Ident(function) = &callee.kind else {
            self.err(
                "E090",
                callee.span,
                "`shows:` calls a fn of the app by its name: `shows: [invites(text)]`",
            );
            return None;
        };
        if !types.is_empty() {
            self.err(
                "E090",
                item.span,
                "a fn `shows:` calls takes no type arguments",
            );
            return None;
        }
        let mut named = Vec::with_capacity(args.len());
        for arg in args {
            let param = match (&arg.name, &arg.value.kind) {
                (None, ExprKind::Ident(param)) => params.iter().find(|p| p.name == *param),
                _ => None,
            };
            let Some(param) = param else {
                self.err(
                    "E090",
                    arg.value.span,
                    format!(
                        "what `{function}` is given in `shows:` is a parameter of the action, \
                         as it is called: `{function}(text)`"
                    ),
                );
                return None;
            };
            named.push(param.name.clone());
        }
        Some(crate::meta::ShownMeta {
            param: function.clone(),
            field: None,
            render,
            call: Some(crate::meta::ShownCall {
                function: String::new(),
                args: named,
            }),
        })
    }

    /// Each `shows:` entry that calls a `fn`: the function is one of the package's own, taking
    /// the parameters it is given, in its order, as their types; the entry names it by its id.
    fn shown_calls(&mut self) {
        for (at, entry, span) in std::mem::take(&mut self.shown_calls) {
            let Some(shown) = self
                .env
                .callables
                .get(at)
                .and_then(|action| action.present.shows.get(entry))
                .cloned()
            else {
                continue;
            };
            let Some(call) = &shown.call else { continue };
            let action = &self.env.callables[at];
            let given: Vec<Ty> = call
                .args
                .iter()
                .filter_map(|name| action.params.iter().find(|p| p.name == *name))
                .map(|p| p.ty.clone())
                .collect();
            let Some(function) = self
                .env
                .own_callable(&shown.param)
                .filter(|c| c.kind == CKind::Fn)
            else {
                self.err(
                    "E090",
                    span,
                    format!(
                        "`shows:` calls `{}`, which is no fn of this app; a `shows:` call names a \
                         `fn` the app declares",
                        shown.param
                    ),
                );
                continue;
            };
            let takes: Vec<Ty> = function.params.iter().map(|p| p.ty.clone()).collect();
            if takes != given {
                let wanted = takes
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join(", ");
                self.err(
                    "E090",
                    span,
                    format!(
                        "`{}` takes ({wanted}), and `shows:` gives it other parameters of the action",
                        shown.param
                    ),
                );
                continue;
            }
            let id = function.id.clone();
            if let Some(call) = self.env.to_mut().callables[at]
                .present
                .shows
                .get_mut(entry)
                .and_then(|shown| shown.call.as_mut())
            {
                call.function = id;
            }
        }
    }

    fn presentation(
        &mut self,
        a: &ast::ActionDecl,
        params: &[ParamInfo],
        result: &Ty,
    ) -> Presentation {
        let target = params.first().and_then(|p| match &p.ty {
            Ty::Record(key) => self.env.type_info(key).cloned(),
            _ => None,
        });
        let at_rest = |cond: &Expr| at_rest(cond, a, target.as_ref(), 0);
        let mut out = Presentation {
            label: action_label(&a.name.name, &a.doc.join("\n")),
            icon: None,
            role: a.role.map(|(r, _)| r.word().to_string()),
            view: None,
            label_text: None,
            icon_when: None,
            on: None,
            key: None,
            group: None,
            export: None,
            did: None,
            did_many: None,
            did_by: None,
            keywords: Vec::new(),
            search: None,
            opens: Vec::new(),
            shows: Vec::new(),
            takes: Vec::new(),
            settles: None,
            field: None,
        };
        let mut seen: Vec<&str> = Vec::new();
        for opt in &a.opts {
            let name = opt.name.name.as_str();
            if seen.contains(&name) {
                self.err("E090", opt.name.span, format!("`{name}:` is given twice"));
                continue;
            }
            seen.push(name);
            match (name, &opt.value.kind) {
                ("icon", ExprKind::Variant { name: icon, args: None }) => {
                    out.icon = self.icon(icon);
                }
                ("icon", ExprKind::If { .. }) => {
                    if let Some(icon) = fallback_icon(&opt.value, &at_rest) {
                        out.icon = prims::icon(&icon.name).map(str::to_string);
                    }
                    out.icon_when = Some(opt.value.clone());
                }
                ("icon", _) => self.err(
                    "E090",
                    opt.value.span,
                    "`icon:` takes an icon written with a dot, such as `icon: .plus`, or an `if` over the target: `icon: if n.pinned { .pin_off } else { .pin }`",
                ),
                ("label", ExprKind::Str(_)) if plain_text(&opt.value).is_some() => {
                    out.label = plain_text(&opt.value).unwrap_or_default();
                }
                ("label", ExprKind::Str(_)) => out.label_text = Some(opt.value.clone()),
                // `if n.pinned { "Unpin" } else { "Pin" }`: read where it is applied, as a button for
                // it draws; the label at rest stands in elsewhere.
                ("label", ExprKind::If { .. }) => {
                    if let Some(label) = fallback_label(&opt.value, &at_rest) {
                        out.label = label;
                    }
                    out.label_text = Some(opt.value.clone());
                }
                ("label", _) => self.err(
                    "E090",
                    opt.value.span,
                    "`label:` takes text in quotes, without `{ }`, such as `label: \"New note\"`, or an `if` over the target: `label: if n.pinned { \"Unpin\" } else { \"Pin\" }`",
                ),
                ("on", _) => out.on = Some(opt.value.clone()),
                // `key: "Ctrl+Enter"`: the shortcut that runs the action while its window has the
                // keyboard, and (on a row's action) while that row is selected.
                ("key", ExprKind::Str(_)) if plain_text(&opt.value).is_some() => {
                    match declared_key(&opt.value) {
                        Ok(key) => out.key = Some(key),
                        Err(said) => self.err("E090", opt.value.span, said),
                    }
                }
                ("key", _) => self.err(
                    "E090",
                    opt.value.span,
                    "`key:` takes a shortcut in quotes, without `{ }`: `key: \"Ctrl+Enter\"`, `key: \"F2\"`, `key: \"e\"`",
                ),
                // `group: "Reply"`: the run of the resource's actions this one stands in, by the
                // app's own name.
                ("group", ExprKind::Str(_)) if plain_text(&opt.value).is_some() => {
                    let group = plain_text(&opt.value).unwrap_or_default();
                    if group.trim().is_empty() {
                        self.err(
                            "E090",
                            opt.value.span,
                            "`group:` names a run of the resource's actions: `group: \"Reply\"`",
                        );
                    } else {
                        out.group = Some(group);
                    }
                }
                ("group", _) => self.err(
                    "E090",
                    opt.value.span,
                    "`group:` takes the run's name in quotes, without `{ }`: `group: \"Reply\"`",
                ),
                // `export: "Markdown"`: the format this action writes its resource in. The system's
                // one Export… lists each format an app publishes, and saves the file the action
                // answers, so the action takes the resource and answers a `File`.
                ("export", ExprKind::Str(_)) if plain_text(&opt.value).is_some() => {
                    let said = plain_text(&opt.value).unwrap_or_default();
                    if said.trim().is_empty() {
                        self.err(
                            "E090",
                            opt.value.span,
                            "`export:` names the format the action writes, as the person reads it: `export: \"Markdown\"`",
                        );
                    } else if !matches!(result, Ty::File) {
                        self.err(
                            "E090",
                            opt.value.span,
                            "an export action answers a file: `action export_markdown(n: Note) -> File (export: \"Markdown\")`",
                        );
                    } else if params.is_empty() {
                        self.err(
                            "E090",
                            opt.value.span,
                            "an export action takes the resource it exports as its first parameter: `export_markdown(n: Note)`",
                        );
                    } else {
                        out.export = Some(said);
                    }
                }
                ("export", _) => self.err(
                    "E090",
                    opt.value.span,
                    "`export:` takes the format in quotes, without `{ }`: `export: \"Markdown\"`",
                ),
                // `did: "moved this"`: what the action did, said after who did it ("Ana moved this").
                // Its words may name a parameter (`did: "scanned at {dpi} dpi"`), and a parameter's
                // value may pick them (`did: if on { "turned it on" } else { "turned it off" }`):
                // history reads them with the step's own arguments.
                ("did", _) => match text::did_words(&opt.value, params) {
                    Ok((said, _)) if said.trim().is_empty() => self.err(
                        "E090",
                        opt.value.span,
                        "`did:` says what the action did, after who did it: `did: \"moved this\"`",
                    ),
                    Ok((said, choice)) => {
                        let mut all = vec![said.as_str()];
                        all.extend(choice.iter().flat_map(|c| c.cases.iter().map(|(_, w)| w.as_str())));
                        let reads: Vec<String> =
                            all.iter().flat_map(|words| text::field_reads(words)).collect();
                        for read in reads {
                            let (declared, secret) = self
                                .env
                                .types
                                .iter()
                                .flat_map(|t| t.fields.iter())
                                .filter(|f| f.name == read)
                                .fold((false, false), |(_, secret), f| (true, secret || f.secret));
                            if !declared {
                                self.err("E090", opt.value.span, format!("`did:` reads `{read}.before` or `{read}.after`, a field of the record the action changes, and no type declares a field `{read}`"));
                            } else if secret {
                                self.err("E090", opt.value.span, format!("`{read}` is secret: history says that it changed and never its value, so `did:` cannot read it"));
                            }
                        }
                        out.did = Some(said);
                        out.did_by = choice;
                    }
                    Err(said) => self.err("E090", opt.value.span, said),
                },
                // `did_many: "moved {count} tasks"`: what it did when it changed several, which a
                // history entry reads in place of `did:` and a count beside it.
                ("did_many", _) => match counted_text(&opt.value) {
                    Some(said) if !said.trim().is_empty() => out.did_many = Some(said),
                    _ => self.err(
                        "E090",
                        opt.value.span,
                        "`did_many:` takes words in quotes, with `{count}` where the number goes: `did_many: \"moved {count} tasks\"`",
                    ),
                },
                // `keywords: ["interrupt", "ctrl+c"]`: other words the system's search finds the
                // action by, each in quotes.
                ("keywords", ExprKind::List(items)) => {
                    let words: Vec<String> = items.iter().filter_map(plain_text).collect();
                    if words.len() == items.len()
                        && words.iter().all(|word| !word.trim().is_empty() && !word.contains(','))
                    {
                        out.keywords = words;
                    } else {
                        self.err(
                            "E090",
                            opt.value.span,
                            "`keywords:` takes words in quotes, without commas: `keywords: [\"interrupt\", \"ctrl+c\"]`",
                        );
                    }
                }
                ("keywords", _) => self.err(
                    "E090",
                    opt.value.span,
                    "`keywords:` takes a list of words in quotes: `keywords: [\"interrupt\", \"ctrl+c\"]`",
                ),
                // `search: Found`: the action answers the system's search over its remote
                // service, and the records of the type `Found` it writes are what the search
                // places.
                ("search", ExprKind::Ident(target)) => {
                    if self.env.own_type(target).is_some() {
                        out.search = Some(target.clone());
                    } else {
                        self.err(
                            "E090",
                            opt.value.span,
                            format!(
                                "`search:` names a type of this package whose records the search places; `{target}` is not one"
                            ),
                        );
                    }
                }
                ("search", _) => self.err(
                    "E090",
                    opt.value.span,
                    "`search:` names the type of the records the action finds: `search: Found`",
                ),
                // `opens: ["text/markdown", .md]`: the kinds of file a person opens this app
                // with, each a media type in quotes or an extension with a dot.
                ("opens", ExprKind::List(items)) => {
                    out.opens = self.opening_kinds(items);
                    if items.is_empty() {
                        self.err(
                            "E090",
                            opt.value.span,
                            "`opens:` names at least one kind of file: a media type in quotes or an extension with a dot, such as `[\"text/markdown\", .md]`",
                        );
                    }
                }
                // `shows: [d.to, d.subject, d.body]`: what a call of the action shows the person
                // asked to allow it, each a parameter or a field of a parameter's record.
                ("shows", ExprKind::List(items)) if !items.is_empty() => {
                    for item in items {
                        let Some(shown) = self.shown(item, params) else {
                            continue;
                        };
                        if shown.call.is_some() {
                            // The action is the next callable declared: its fn is checked once
                            // every callable is.
                            let at = self.env.callables.len();
                            self.shown_calls.push((at, out.shows.len(), item.span));
                        }
                        out.shows.push(shown);
                    }
                }
                ("shows", _) => self.err(
                    "E090",
                    opt.value.span,
                    "`shows:` lists what a call of the action shows the person asked to allow it, each a parameter, a field of one or a fn of them: `shows: [d.to, d.subject, invites(d.body)]`",
                ),
                // `takes: ["User name", ("Password", .secret)]`: what the person types where they
                // answer the action's ask; the action reads it from their approve.
                ("takes", ExprKind::List(items)) if !items.is_empty() => {
                    out.takes = items.iter().filter_map(|item| self.take(item)).collect();
                }
                ("takes", _) => self.err(
                    "E090",
                    opt.value.span,
                    "`takes:` lists what the person types where they answer the action's ask, each words in quotes, a secret as `(\"Password\", .secret)`: `takes: [\"User name\", (\"Password\", .secret)]`",
                ),
                ("opens", _) => self.err(
                    "E090",
                    opt.value.span,
                    "`opens:` takes a list of the kinds of file the action opens, each a media type in quotes or an extension with a dot: `opens: [\"text/markdown\", .md, .markdown]`",
                ),
                // `field: comments`: the field of its resource the action writes, so its grant
                // and its change are decided under it, where the app's body writes it.
                ("field", ExprKind::Ident(name)) => out.field = Some(name.clone()),
                ("field", _) => self.err(
                    "E090",
                    opt.value.span,
                    "`field:` names the field of the action's resource it writes: `field: comments`",
                ),
                // `settles: t.status`: the action is how the target's field takes a value, so a
                // control bound to the field runs it with the value chosen.
                ("settles", _) => out.settles = self.settled_field(a, params, &opt.value),
                (other, _) => self.err(
                    "E090",
                    opt.name.span,
                    format!("an action takes the options `icon:`, `label:`, `on:`, `key:`, `group:`, `export:`, `did:`, `keywords:`, `search:`, `opens:`, `shows:`, `takes:`, `settles:` and `field:`; `{other}:` is not one. Mark the main action with `primary action` and a destructive one with `destructive action`"),
                ),
            }
        }
        out
    }

    /// The id of the field `settles:` names (`settles: t.status`): a field of the record the
    /// action takes first, whose value its next parameter takes, every parameter after that
    /// having a default. A control bound to the field then runs the action with the target and
    /// the value chosen, so what the action keeps in step with the field (a task's `done`, its
    /// subtasks) follows any way the field is set.
    fn settled_field(
        &mut self,
        a: &ast::ActionDecl,
        params: &[ParamInfo],
        value: &Expr,
    ) -> Option<String> {
        let usage = "`settles:` names the field of the action's target it sets, written on the target: `settles: t.status`";
        let ExprKind::Field { base, name } = &value.kind else {
            self.err("E090", value.span, usage);
            return None;
        };
        let target = params.first();
        let named_target =
            matches!(&base.kind, ExprKind::Ident(b) if target.is_some_and(|t| t.name == *b));
        let key = match target.map(|t| &t.ty) {
            Some(Ty::Record(key)) if named_target => key.clone(),
            _ => {
                self.err(
                    "E090",
                    base.span,
                    format!("{usage}; the target is the record the action takes first"),
                );
                return None;
            }
        };
        let Some(field) = self
            .env
            .type_info(&key)
            .and_then(|t| t.field(&name.name))
            .cloned()
        else {
            self.err(
                "E090",
                name.span,
                format!(
                    "`settles:` names a field of `{}`; `{}` is not one",
                    key.name, name.name
                ),
            );
            return None;
        };
        // A text is spliced where it is typed and a container changes by its items: neither is
        // set whole, so no action stands for setting it.
        if field.merge != MergeKind::Register {
            self.err(
                "E090",
                name.span,
                format!(
                    "`settles:` names a field set whole, such as a case, a date or a person; `{}` is changed where it is typed or by its items",
                    field.name
                ),
            );
            return None;
        }
        match params.get(1) {
            Some(next) if next.ty == field.ty => {}
            Some(next) => {
                let (said, wanted) = (
                    next.ty.display(&self.env.app),
                    field.ty.display(&self.env.app),
                );
                self.err(
                    "E090",
                    value.span,
                    format!(
                        "`settles: {}` gives the action the value chosen for the field as `{}`, which takes a {said}; the field holds a {wanted}",
                        field.name, next.name
                    ),
                );
                return None;
            }
            None => {
                self.err(
                    "E090",
                    value.span,
                    format!(
                        "`settles: {}` gives the action the value chosen for the field: take it after the target, such as `{}: {}`",
                        field.name,
                        field.name,
                        field.ty.display(&self.env.app)
                    ),
                );
                return None;
            }
        }
        if let Some(rest) = a.params.iter().skip(2).find(|p| p.default.is_none()) {
            self.err(
                "E090",
                rest.name.span,
                format!(
                    "`settles:` runs the action with the target and the value chosen alone, so `{}` needs a default",
                    rest.name.name
                ),
            );
            return None;
        }
        Some(field.id)
    }

    /// The kebab-case name of the icon `.name`, or an error naming close ones.
    fn icon(&mut self, name: &ast::Ident) -> Option<String> {
        if let Some(kebab) = prims::icon(&name.name) {
            return Some(kebab.to_string());
        }
        self.err("E091", name.span, prims::unknown_icon(&name.name));
        None
    }

    /// What an `initial action` may be: it takes one resource of a type of the package's own and
    /// nothing else, answers nothing, reads nothing a replay would have to answer and holds no
    /// requirement, since the platform applies it wherever such a resource is made. A type has
    /// one, and a type whose origin derives its content has none.
    fn initial_actions(&mut self, module: &ast::Module) {
        let mut seen: Vec<(TypeKey, String)> = Vec::new();
        for item in &module.items {
            let Item::Action(a) = item else { continue };
            let Some((ast::ActionRole::Initial, span)) = a.role else {
                continue;
            };
            let name = &a.name.name;
            let target = self
                .own_action(a)
                .and_then(|c| c.params.first())
                .and_then(|p| match &p.ty {
                    Ty::Record(key) if key.app == self.env.app && !crate::host::is_value(key) => {
                        Some(key.clone())
                    }
                    _ => None,
                });
            let Some(target) = target else {
                self.err("E143", span, format!("an initial action says what a new resource of one of the package's types starts with, so it takes that resource first; `{name}` takes none. Write `initial action {name}(r: T)` with `T` a type of this package"));
                continue;
            };
            let refusal = if a.params.len() > 1 {
                Some(format!(
                    "the platform applies `{name}` as each `{0}` is made, with nothing but the new `{0}`; it takes no other parameter. Remove the others",
                    target.name
                ))
            } else if a.result.is_some() {
                Some(format!(
                    "the platform applies `{name}` as each `{}` is made and reads no answer; remove its result type",
                    target.name
                ))
            } else if !a.uses.is_empty() {
                Some(format!(
                    "a new `{}` starts the same wherever and whenever it is made, so `{name}` reads no effect; remove `uses`",
                    target.name
                ))
            } else if !a.requires.is_empty() || !a.applies.is_empty() {
                Some(format!(
                    "every new `{}` starts with what `{name}` writes, so it holds no `require` or `applies`; write the condition as an `if` in its body",
                    target.name
                ))
            } else if self
                .env
                .type_info(&target)
                .and_then(|info| info.origin.as_deref())
                .is_some_and(crate::origin::is_derived)
            {
                Some(format!(
                    "`{}` holds what its origin derives, written again at every start; it starts with nothing of its own, so it has no initial action. Remove `{name}`",
                    target.name
                ))
            } else {
                None
            };
            if let Some(refusal) = refusal {
                self.err("E143", span, refusal);
                continue;
            }
            if let Some((_, first)) = seen.iter().find(|(k, _)| *k == target) {
                self.err("E143", span, format!("`{}` already starts with `{first}`; a type has one initial action. Write what `{name}` adds in `{first}`", target.name));
                continue;
            }
            seen.push((target, name.clone()));
        }
    }

    /// What an `opened action` or a `closed action` may be: it takes one resource of a type of
    /// the package's own and nothing else, and answers nothing, since the platform runs it with
    /// nothing but the resource a person opened, or whose window closed. A type has one of each.
    fn opened_actions(&mut self, module: &ast::Module) {
        let mut seen: Vec<(ast::ActionRole, TypeKey, String)> = Vec::new();
        for item in &module.items {
            let Item::Action(a) = item else { continue };
            let Some((role @ (ast::ActionRole::Opened | ast::ActionRole::Closed), span)) = a.role
            else {
                continue;
            };
            let (word, doing) = if role == ast::ActionRole::Opened {
                ("opened", "opening")
            } else {
                ("closed", "closing a window of")
            };
            let name = &a.name.name;
            let target = self
                .own_action(a)
                .and_then(|c| c.params.first())
                .and_then(|p| match &p.ty {
                    Ty::Record(key) if key.app == self.env.app && !crate::host::is_value(key) => {
                        Some(key.clone())
                    }
                    _ => None,
                });
            let Some(target) = target else {
                self.err("E143", span, format!("an {word} action says what {doing} a resource of one of the package's types does, so it takes that resource first; `{name}` takes none. Write `{word} action {name}(r: T)` with `T` a type of this package"));
                continue;
            };
            let refusal = if a.params.len() > 1 {
                Some(format!(
                    "the platform runs `{name}` on {doing} a `{0}`, with nothing but that `{0}`; it takes no other parameter. Remove the others",
                    target.name
                ))
            } else if a.result.is_some() {
                Some(format!(
                    "the platform runs `{name}` on {doing} a `{}` and reads no answer; remove its result type",
                    target.name
                ))
            } else {
                None
            };
            if let Some(refusal) = refusal {
                self.err("E143", span, refusal);
                continue;
            }
            if let Some((_, _, first)) = seen.iter().find(|(r, k, _)| *r == role && *k == target) {
                self.err("E143", span, format!("{doing} a `{}` already runs `{first}`; a type has one {word} action. Write what `{name}` adds in `{first}`", target.name));
                continue;
            }
            seen.push((role, target, name.clone()));
        }
    }

    /// At most one `primary` action per target type (its first parameter's record type).
    fn one_primary(&mut self, module: &ast::Module) {
        let mut seen: Vec<(TypeKey, String)> = Vec::new();
        for item in &module.items {
            let Item::Action(a) = item else { continue };
            let Some((ast::ActionRole::Primary, span)) = a.role else {
                continue;
            };
            let target = self
                .own_action(a)
                .and_then(|c| c.params.first())
                .and_then(|p| match &p.ty {
                    Ty::Record(key) => Some(key.clone()),
                    _ => None,
                });
            let Some(target) = target else {
                self.err("E090", span, format!("a primary action is the main thing to do with a resource, so its first parameter is a record; `{}` has none. Remove `primary`, or take the resource first", a.name.name));
                continue;
            };
            if let Some((_, first)) = seen.iter().find(|(k, _)| *k == target) {
                self.err("E090", span, format!("`{}` already has a primary action, `{first}`; a resource has one. Remove `primary` from `{}` or from `{first}`", target.name, a.name.name));
                continue;
            }
            seen.push((target, a.name.name.clone()));
        }
    }

    /// What an action with `opens:` may be: it takes one of the package's roots and the file, and
    /// nothing else, since the launch hands it nothing but those two, and what a person's own file
    /// system opens with the app is a record of the app's. One action of an app opens a kind of
    /// file, so no two of them can be handed the same one.
    fn opening_actions(&mut self, module: &ast::Module) {
        let mut seen: Vec<(String, String)> = Vec::new();
        for item in &module.items {
            let Item::Action(a) = item else { continue };
            let Some(opt) = a.opts.iter().find(|opt| opt.name.name == "opens") else {
                continue;
            };
            let Some((root, files, kinds)) = self.own_action(a).map(|c| {
                (
                    c.params.first().and_then(|p| match &p.ty {
                        Ty::Record(key) => self.env.roots.contains(key).then(|| key.clone()),
                        _ => None,
                    }),
                    c.params.get(1).is_some_and(|p| p.ty == Ty::File) && c.params.len() == 2,
                    c.present.opens.clone(),
                )
            }) else {
                continue;
            };
            let Some(root) = root else {
                self.err(
                    "E090",
                    opt.name.span,
                    format!(
                        "an app opens a file in the record its action acts on, and the action a file opens takes a root of the package first: `{}` takes no root. Write it with the package's root first, such as `{}(r: R, file: File)`",
                        a.name.name, a.name.name
                    ),
                );
                continue;
            };
            if !files {
                self.err(
                    "E090",
                    opt.name.span,
                    format!(
                        "`{}` opens no file: the action a file is opened with takes the root it opens into and the file, and nothing else (`{}(r: {}, file: File)`)",
                        a.name.name, a.name.name, root.name
                    ),
                );
                continue;
            }
            for kind in &kinds {
                if let Some((_, holder)) = seen.iter().find(|(held, _)| held == kind) {
                    self.err(
                        "E090",
                        opt.value.span,
                        format!(
                            "`{kind}` is opened by `{holder}` already: one action of an app opens a kind of file. Move what `{}` does to one of them, or name another kind",
                            a.name.name
                        ),
                    );
                    continue;
                }
                seen.push((kind.clone(), a.name.name.clone()));
            }
        }
    }

    /// The kinds of file an `opens:` list names, each a media type (`text/markdown`) or an extension
    /// without its dot (`md`): what the app's manifest offers to open.
    fn opening_kinds(&mut self, items: &[Expr]) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        let token = |part: &str| {
            !part.is_empty()
                && part
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "!#$&-^_.+*".contains(c))
        };
        for item in items {
            let kind = match &item.kind {
                ExprKind::Str(_) => plain_text(item).and_then(|text| {
                    let text = text.trim().to_ascii_lowercase();
                    let (kind, subtype) = text.split_once('/')?;
                    (token(kind) && token(subtype)).then_some(text)
                }),
                ExprKind::Variant { name, args: None } => {
                    let extension = name.name.to_ascii_lowercase();
                    token(&extension).then_some(extension)
                }
                _ => None,
            };
            let Some(kind) = kind else {
                self.err(
                    "E090",
                    item.span,
                    "`opens:` takes a media type in quotes, such as `\"text/markdown\"`, or an extension with a dot, such as `.md`",
                );
                continue;
            };
            if !out.contains(&kind) {
                out.push(kind);
            }
        }
        out
    }

    /// Two actions of one scope that answer the same shortcut: one would silently take the other's
    /// key wherever both are offered. A scope is what an action's key is answered on
    /// ([`Self::shortcut_scope`]): a row's type, or the window.
    fn one_shortcut_each(&mut self, module: &ast::Module) {
        let mut seen: Vec<(Option<TypeKey>, String, String)> = Vec::new();
        for item in &module.items {
            let Item::Action(a) = item else { continue };
            let span = a
                .opts
                .iter()
                .find(|o| o.name.name == "key")
                .map_or(a.name.span, |o| o.value.span);
            let Some(key) = self
                .env
                .own_callable(&a.name.name)
                .and_then(|c| c.present.key.clone())
            else {
                continue;
            };
            let scope = self.own_action(a).and_then(|c| self.shortcut_scope(c));
            if let Some((_, _, holder)) = seen.iter().find(|(s, k, _)| *s == scope && *k == key) {
                let said = match &scope {
                    Some(ty) => format!(
                        "`{key}` is already `{holder}`'s shortcut on `{}`: two of its actions cannot answer the same keys",
                        ty.name
                    ),
                    None => format!(
                        "`{key}` is already `{holder}`'s shortcut: two actions of the window cannot answer the same keys"
                    ),
                };
                self.err("E090", span, said);
                continue;
            }
            seen.push((scope, key, a.name.name.clone()));
        }
    }

    /// One action settles a field: a control bound to it runs that one.
    fn one_settler_each(&mut self, module: &ast::Module) {
        let mut seen: Vec<(String, String)> = Vec::new();
        for item in &module.items {
            let Item::Action(a) = item else { continue };
            let Some(field) = self.own_action(a).and_then(|c| c.present.settles.clone()) else {
                continue;
            };
            let span = a
                .opts
                .iter()
                .find(|o| o.name.name == "settles")
                .map_or(a.name.span, |o| o.value.span);
            if let Some((_, holder)) = seen.iter().find(|(f, _)| *f == field) {
                let said = format!(
                    "`{holder}` settles this field already: a control bound to it runs one action"
                );
                self.err("E090", span, said);
                continue;
            }
            seen.push((field, a.name.name.clone()));
        }
    }

    /// What an action's shortcut is answered on: the first record it takes that is not the app's
    /// root, or `None` for one offered on the root alone, which its window answers wherever the
    /// person is.
    fn shortcut_scope(&self, c: &Callable) -> Option<TypeKey> {
        c.params.iter().find_map(|p| match &p.ty {
            Ty::Record(key) if !self.env.roots.contains(key) => Some(key.clone()),
            _ => None,
        })
    }

    fn states(&mut self, v: &ast::ViewDecl, lock: &IdsLock) {
        for s in &v.body {
            let ast::UiKind::State(d) = &s.kind else {
                continue;
            };
            if self
                .env
                .states
                .iter()
                .any(|x| x.view == v.name.name && x.name == d.name.name)
            {
                self.err(
                    "E012",
                    d.name.span,
                    format!("view `{}` already declares `{}`", v.name.name, d.name.name),
                );
                continue;
            }
            let ty = self.resolve_type(&d.ty, false);
            if matches!(ty, Ty::Action | Ty::View) {
                self.err("E066", d.ty.span, format!("view state cannot hold `{ty}`; it holds values: scalars, Text, records, enums, List and Option"));
            }
            self.env.to_mut().states.push(StateInfo {
                view: v.name.name.clone(),
                name: d.name.name.clone(),
                id: id_of(lock, &format!("{}.{}", v.name.name, d.name.name)),
                ty,
                kept: d.kept,
            });
        }
    }

    /// `root T`, `default view v for T`, `row view v for T`, and the app's icon.
    fn package_decls(&mut self, module: &ast::Module) {
        if let Some(icon) = &module.app.icon
            && prims::icon(icon).is_none()
        {
            self.err("E091", module.app.span, prims::unknown_icon(icon));
        }
        // Roots first, so a default view may name one.
        let roots_first = module
            .items
            .iter()
            .filter(|i| matches!(i, Item::Root(_)))
            .chain(module.items.iter().filter(|i| !matches!(i, Item::Root(_))));
        for item in roots_first {
            match item {
                Item::Root(r) => {
                    let Some(key) = self.own_document(&r.ty, "root") else {
                        continue;
                    };
                    if let Some(name) = &r.name {
                        if !name_case_ok(&name.name, false) {
                            self.err(
                                "E016",
                                name.span,
                                format!(
                                    "a root's name starts with a lowercase letter; rename `{}`",
                                    name.name
                                ),
                            );
                        }
                        if self.env.named_roots.iter().any(|(n, _)| *n == name.name) {
                            self.err(
                                "E011",
                                name.span,
                                format!("the root `{}` is declared twice", name.name),
                            );
                            continue;
                        }
                        self.env
                            .to_mut()
                            .named_roots
                            .push((name.name.clone(), key.clone()));
                    }
                    if self.env.roots.contains(&key) {
                        self.err(
                            "E011",
                            r.span,
                            format!("`{}` is declared a root twice", key.name),
                        );
                        continue;
                    }
                    if r.device {
                        self.env.to_mut().device_roots.push(key.clone());
                    }
                    self.env.to_mut().roots.push(key);
                }
                Item::RowView(d) => self.row_view_decl(d),
                Item::PlaceView(d) => self.place_view_decl(d),
                Item::DefaultView(d) => {
                    let named = match &d.ty.kind {
                        TypeExprKind::Named(path) => match path.as_slice() {
                            [one] => self
                                .env
                                .named_roots
                                .iter()
                                .find(|(n, _)| *n == one.name)
                                .map(|(_, k)| k.clone()),
                            _ => None,
                        },
                        _ => None,
                    };
                    let Some(key) = named.or_else(|| self.own_document(&d.ty, "default view"))
                    else {
                        continue;
                    };
                    if self.env.default_views.iter().any(|(k, _)| *k == key) {
                        self.err(
                            "E011",
                            d.span,
                            format!("`{}` has two default views", key.name),
                        );
                        continue;
                    }
                    let fits = self
                        .env
                        .own_callable(&d.view.name)
                        .filter(|c| c.kind == CKind::View)
                        .map(|c| matches!(c.params.as_slice(), [p] if p.ty == Ty::Record(key.clone())));
                    match fits {
                        Some(true) => self
                            .env
                            .to_mut()
                            .default_views
                            .push((key, d.view.name.clone())),
                        Some(false) => self.err("E018", d.view.span, format!("the default view of `{}` takes the resource and nothing else: `view {}(x: {})`", key.name, d.view.name, key.name)),
                        None => self.err("E018", d.view.span, format!("`{}` is not a view of this package", d.view.name)),
                    }
                }
                Item::Views(d) => self.views_decl(d),
                _ => {}
            }
        }
        let unnamed: Vec<(Span, String)> = self
            .env
            .views_of
            .iter()
            .filter_map(|(key, views, span)| {
                let (_, default) = self.env.default_views.iter().find(|(k, _)| k == key)?;
                (!views.iter().any(|v| &v.name == default)).then(|| {
                    (
                        *span,
                        format!(
                            "the views of `{}` leave out its default view `{default}`, the one a window opens on",
                            key.name
                        ),
                    )
                })
            })
            .collect();
        for (span, what) in unnamed {
            self.err("E018", span, what);
        }
        // A root each device keeps its own (`device root readings: Readings`) is the app's own
        // state: its window is never of it, so it is no view of a person's to open. A package
        // that roots only what a device keeps (Backups) opens over that device's own, though.
        let device_is_the_window = self
            .env
            .roots
            .iter()
            .all(|k| self.env.device_roots.contains(k));
        let missing: Vec<TypeKey> = self
            .env
            .roots
            .iter()
            .filter(|k| device_is_the_window || !self.env.device_roots.contains(k))
            // An app's preferences are read and set in Settings, never opened as the app's own
            // root: they need no default view.
            .filter(|k| !self.env.prefs.contains(k))
            .filter(|k| !self.env.default_views.iter().any(|(d, _)| d == *k))
            .cloned()
            .collect();
        for key in missing {
            let span = module
                .items
                .iter()
                .find_map(|i| match i {
                    Item::Root(r) => Some(r.span),
                    _ => None,
                })
                .unwrap_or_default();
            self.err("E018", span, format!("the root `{0}` has no default view, which is what opening it shows; add `default view <view> for {0}`", key.name));
        }
        // Keys of its own are the record's: the root's, which the package keeps in one record.
        for item in &module.items {
            if let Item::Type(t) = item
                && t.sealed
                && !self.env.roots.iter().any(|root| root.name == t.name.name)
            {
                let words = format!(
                    "`{}` is no root, and only the root's record is sealed; seal the type `root` names",
                    t.name.name
                );
                self.err("E150", t.name.span, words);
            }
        }
        self.window_decls(module);
    }

    /// `windows: .personal` and `document: root` (or `root.items`) in the app's header: what a
    /// window shows one of is a root the app names, or a collection of records that root holds,
    /// and windows are said personal only where they are not already.
    fn window_decls(&mut self, module: &ast::Module) {
        let app = &module.app;
        if app.personal_windows && app.own_resources {
            self.err(
                "E146",
                app.span,
                "`windows: .personal` says what `resources: .own` already does: an app whose \
                 resources are each member's own shows them in windows only that member has. \
                 Leave out `windows: .personal`"
                    .to_owned(),
            );
        }
        self.window_opening(app);
        let Some(ast::WindowDocument {
            root: document,
            items,
        }) = &app.document
        else {
            return;
        };
        if let Some((_, key)) = self
            .env
            .named_roots
            .iter()
            .find(|(n, _)| *n == document.name)
        {
            let Some(items) = items else {
                return;
            };
            if self.env.root_items(&document.name, &items.name).is_some() {
                return;
            }
            let collections: Vec<String> = self
                .env
                .type_info(key)
                .map(|info| {
                    info.fields
                        .iter()
                        .filter(|f| self.env.root_items(&document.name, &f.name).is_some())
                        .map(|f| format!("`{}.{}`", document.name, f.name))
                        .collect()
                })
                .unwrap_or_default();
            let root = &document.name;
            let field = &items.name;
            let what = if collections.is_empty() {
                format!(
                    "`document: {root}.{field}` names the items each window shows one of, and \
                     the root `{root}` holds no collection of records: a window shows the root \
                     itself with `document: {root}`, or one record of a field \
                     `{field}: Collection<T>` the root gains"
                )
            } else {
                format!(
                    "`{root}` holds no collection of records `{field}`; the items a window may \
                     show one of are {}",
                    collections.join(", ")
                )
            };
            self.err("E147", items.span, what);
            return;
        }
        let unnamed = self
            .env
            .roots
            .iter()
            .find(|key| {
                key.name == document.name && !self.env.named_roots.iter().any(|(_, k)| k == *key)
            })
            .map(|key| key.name.clone());
        let named: Vec<String> = self
            .env
            .named_roots
            .iter()
            .map(|(n, _)| format!("`{n}`"))
            .collect();
        let what = if let Some(ty) = unnamed {
            format!(
                "`document: {ty}` names a type; it names the root by its name. Give the root \
                 one, `root {}: {ty}`, and write that name here",
                crate::meta::in_words(&ty).replace(' ', "_")
            )
        } else if named.is_empty() {
            format!(
                "`document: {0}` names a root the app keeps one of for each window, and the app \
                 declares no named root: add one, such as `root {0}: Document`",
                document.name
            )
        } else {
            format!(
                "`document: {}` names no root of this app; its named roots are {}",
                document.name,
                named.join(", ")
            )
        };
        self.err("E147", document.span, what);
    }

    /// `window: v for R` in the app's header: the view the app's window opens and the root it
    /// opens over. Both are this package's, and the view takes exactly that root, as a default
    /// view does.
    fn window_opening(&mut self, app: &ast::AppHeader) {
        let Some(opening) = &app.window else {
            return;
        };
        let key = self
            .env
            .named_roots
            .iter()
            .find(|(name, _)| *name == opening.root.name)
            .map(|(_, key)| key.clone())
            .or_else(|| {
                self.env
                    .types
                    .iter()
                    .find(|info| info.key.app == self.env.app && info.key.name == opening.root.name)
                    .map(|info| info.key.clone())
            });
        let Some(key) = key else {
            self.err(
                "E018",
                opening.root.span,
                format!(
                    "`{}` is no record type of this package, so the app's window cannot open over \
                     it: `window: {} for <root>` names one of the app's roots",
                    opening.root.name, opening.view.name
                ),
            );
            return;
        };
        if !self.env.roots.contains(&key) {
            self.err(
                "E018",
                opening.root.span,
                format!(
                    "`{}` is no root, so the app's window cannot open over it; declare \
                     `root {0}` or name a named root (`root notes: {0}`)",
                    opening.root.name
                ),
            );
            return;
        }
        let fits = self
            .env
            .own_callable(&opening.view.name)
            .filter(|callable| callable.kind == CKind::View)
            .map(|callable| {
                matches!(callable.params.as_slice(), [p] if p.ty == Ty::Record(key.clone()))
            });
        match fits {
            Some(true) => {
                let view = opening.view.name.clone();
                self.env.to_mut().window = Some((key, view));
            }
            Some(false) => self.err(
                "E018",
                opening.view.span,
                format!(
                    "the window's view of `{}` takes the resource and nothing else: \
                     `view {}(x: {})`",
                    key.name, opening.view.name, key.name
                ),
            ),
            None => self.err(
                "E018",
                opening.view.span,
                format!(
                    "`{}` is not a view of this package, so it cannot be the app's window",
                    opening.view.name
                ),
            ),
        }
    }

    /// A type that says when it is live names the view that shows it then: `view live(x: T)`, the
    /// resource alone, which the shell draws in the bar, quick settings and on the lock screen.
    fn live_views(&mut self, module: &ast::Module) {
        for item in &module.items {
            let Item::Type(t) = item else { continue };
            let Some(live) = &t.live else { continue };
            let Some(at) = self
                .env
                .types
                .iter()
                .position(|x| x.key.app == self.env.app && x.key.name == t.name.name)
            else {
                continue;
            };
            if self.env.types[at].live.is_none() {
                // Its condition was refused already.
                continue;
            }
            let key = self.env.types[at].key.clone();
            let view = self
                .env
                .own_callable("live")
                .filter(|c| c.kind == CKind::View)
                .map(|c| {
                    (
                        c.id.clone(),
                        matches!(c.params.as_slice(), [p] if p.ty == Ty::Record(key.clone())),
                    )
                });
            match view {
                Some((id, true)) => {
                    if let Some(meta) = self.env.to_mut().types[at].live.as_mut() {
                        meta.view = id;
                    }
                }
                Some((_, false)) => {
                    self.env.to_mut().types[at].live = None;
                    self.err(
                        "E107",
                        live.span,
                        format!(
                            "`{0}` is live when its condition holds, and the shell shows it then with `view live(x: {0})`; the package's view `live` takes something else. It takes the resource and nothing else",
                            key.name
                        ),
                    );
                }
                None => {
                    self.env.to_mut().types[at].live = None;
                    self.err(
                        "E107",
                        live.span,
                        format!(
                            "`{0}` says when it is live but declares no view of it then; add `view live(x: {0}) {{ ... }}`, which the bar, quick settings and the lock screen show, its buttons calling `{0}`'s actions",
                            key.name
                        ),
                    );
                }
            }
        }
    }

    /// The own record type a package declaration names.
    fn own_document(&mut self, te: &TypeExpr, what: &str) -> Option<TypeKey> {
        match self.resolve_type(te, false) {
            Ty::Record(key) if key.app == self.env.app => Some(key),
            Ty::Error => None,
            other => {
                let t = other.display(&self.env.app);
                self.err(
                    "E018",
                    te.span,
                    format!("a {what} is one of this package's record types, not {t}"),
                );
                None
            }
        }
    }

    /// The places the view's window can be opened at, each once: `on show week: ...`.
    fn places(&mut self, v: &ast::ViewDecl, lock: &IdsLock) {
        for place in v.body.iter().filter_map(ast::place_of) {
            let key = crate::ids::place_key(&v.name.name, &place.name.name);
            if self.env.places.contains_key(&key) {
                self.err(
                    "E011",
                    place.name.span,
                    format!(
                        "the place `{}` is declared twice in view `{}`",
                        place.name.name, v.name.name
                    ),
                );
                continue;
            }
            let id = id_of(lock, &key);
            self.env.to_mut().places.insert(key.clone(), id);
            let opts = self.place_opts(&place.opts);
            self.env.to_mut().place_opts.insert(key, opts);
        }
    }

    /// What a place's options say: a key and an icon, each once, written as an action's are.
    fn place_opts(&mut self, opts: &[ast::ActionOpt]) -> PlaceOpts {
        let mut out = PlaceOpts::default();
        let mut seen: Vec<&str> = Vec::new();
        for opt in opts {
            let name = opt.name.name.as_str();
            if seen.contains(&name) {
                self.err("E090", opt.name.span, format!("`{name}:` is given twice"));
                continue;
            }
            seen.push(name);
            match (name, &opt.value.kind) {
                (
                    "icon",
                    ExprKind::Variant {
                        name: icon,
                        args: None,
                    },
                ) => {
                    out.icon = self.icon(icon);
                }
                ("icon", _) => self.err(
                    "E090",
                    opt.value.span,
                    "a place's `icon:` is an icon written with a dot, such as `icon: .layers`",
                ),
                ("key", ExprKind::Str(_)) if plain_text(&opt.value).is_some() => {
                    match declared_key(&opt.value) {
                        Ok(key) => out.key = Some(key),
                        Err(said) => self.err("E090", opt.value.span, said),
                    }
                }
                ("key", _) => self.err(
                    "E090",
                    opt.value.span,
                    "a place's `key:` is a shortcut in quotes, without `{ }`: `key: \"2\"`",
                ),
                _ => self.err(
                    "E090",
                    opt.name.span,
                    format!("a place takes `key:` and `icon:`, not `{name}:`"),
                ),
            }
        }
        out
    }

    fn anchors(&mut self, v: &ast::ViewDecl, lock: &IdsLock) {
        let mut names = Vec::new();
        collect(&v.body, &mut names);
        let mut seen: HashSet<String> = HashSet::new();
        for a in names {
            if !seen.insert(a.name.clone()) {
                self.err(
                    "E011",
                    a.span,
                    format!(
                        "the anchor `#{}` is used twice in view `{}`",
                        a.name, v.name.name
                    ),
                );
                continue;
            }
            let key = format!("{}#{}", v.name.name, a.name);
            let id = id_of(lock, &key);
            self.env.to_mut().anchors.insert(key, id);
        }
    }
}

pub fn resolve_type_expr(env: &Env, te: &TypeExpr, diags: &mut Vec<Diagnostic>) -> Ty {
    resolve_type_expr_in(env, None, te, diags)
}

/// [`resolve_type_expr`], with a plain type name read as the package `ns` declares it: the package
/// whose `template view` is expanding.
pub fn resolve_type_expr_in(
    env: &Env,
    ns: Option<&str>,
    te: &TypeExpr,
    diags: &mut Vec<Diagnostic>,
) -> Ty {
    let app = ns.unwrap_or(&env.app);
    let own_types = env
        .types
        .iter()
        .filter(|t| t.key.app == app)
        .map(|t| t.key.name.clone())
        .collect();
    let own_enums = env
        .enums
        .iter()
        .filter(|t| t.key.app == app)
        .map(|t| t.key.name.clone())
        .collect();
    let mut r = Resolver {
        env: std::borrow::Cow::Borrowed(env),
        diags,
        ns: ns.map(str::to_owned),
        own_types,
        own_enums,
        own_aliases: HashMap::new(),
        resolving: Vec::new(),
        shown_calls: Vec::new(),
    };
    r.resolve_type(te, false)
}

/// The one expression of a block written as `{ e }`.
fn block_expr(b: &ast::Block) -> Option<&Expr> {
    match b.stmts.as_slice() {
        [
            ast::Stmt {
                kind: ast::StmtKind::Expr(e),
                ..
            },
        ] => Some(e),
        _ => None,
    }
}

/// What an `if` of `label:` or `icon:` shows where it is not evaluated (a menu of every item,
/// History): the branch a target at rest takes when [`at_rest`] can tell, else the `else` branch.
fn fallback<T>(
    e: &Expr,
    leaf: &impl Fn(&Expr) -> Option<T>,
    at_rest: &impl Fn(&Expr) -> Option<bool>,
) -> Option<T> {
    match &e.kind {
        ExprKind::If { cond, then, els } => {
            let then = || block_expr(then).and_then(|x| fallback(x, leaf, at_rest));
            let els = || els.as_deref().and_then(|x| fallback(x, leaf, at_rest));
            if at_rest(cond) == Some(true) {
                then().or_else(els)
            } else {
                els().or_else(then)
            }
        }
        ExprKind::Block(b) => block_expr(b).and_then(|x| fallback(x, leaf, at_rest)),
        _ => leaf(e),
    }
}

fn fallback_label(e: &Expr, at_rest: &impl Fn(&Expr) -> Option<bool>) -> Option<String> {
    fallback(e, &plain_text, at_rest)
}

fn fallback_icon(e: &Expr, at_rest: &impl Fn(&Expr) -> Option<bool>) -> Option<ast::Ident> {
    fallback(
        e,
        &|x: &Expr| match &x.kind {
            ExprKind::Variant { name, args: None } => Some(name.clone()),
            _ => None,
        },
        at_rest,
    )
}

/// The value of an action option's condition for a target at rest (each Bool field at its default)
/// invoked with every parameter's default: `n.pinned` is `false`, and `done` with `done: Bool = not
/// item.done` is `true`. `None` for a condition that reads anything else.
fn at_rest(cond: &Expr, a: &ast::ActionDecl, target: Option<&TypeInfo>, depth: u8) -> Option<bool> {
    if depth > 8 {
        return None;
    }
    let deeper = |e: &Expr| at_rest(e, a, target, depth.saturating_add(1));
    match &cond.kind {
        ExprKind::Bool(b) => Some(*b),
        ExprKind::Unary {
            op: UnOp::Not,
            operand,
        } => deeper(operand).map(|b| !b),
        ExprKind::Block(b) => block_expr(b).and_then(deeper),
        ExprKind::Ident(name) => a
            .params
            .iter()
            .skip(1)
            .find(|p| &p.name.name == name)
            .and_then(|p| p.default.as_deref())
            .and_then(deeper),
        ExprKind::Field { base, name } => {
            let ExprKind::Ident(base) = &base.kind else {
                return None;
            };
            if a.params.first().is_none_or(|p| &p.name.name != base) {
                return None;
            }
            let field = target?.field(&name.name)?;
            match (&field.ty, &field.default) {
                (Ty::Bool, None) => Some(false),
                (Ty::Bool, Some(value)) => value.as_bool(),
                _ => None,
            }
        }
        _ => None,
    }
}

/// Whether source writes a type with this name (`List<T>`): a name that takes a type argument names
/// none of a package's.
fn is_type_former(name: &str) -> bool {
    matches!(
        name,
        "List" | "Set" | "Map" | "Collection" | "Option" | "Result" | "Filter" | "Sort"
    )
}

fn type_former_error(name: &str) -> String {
    format!(
        "`{name}` is how the language writes a type (`{name}<…>`), not a name for one; name yours differently"
    )
}

/// An enum value as the runtime stores it in a register (see the runtime's `value::to_json`).
pub fn enum_json(
    ty: &str,
    variant: &str,
    fields: &serde_json::Map<String, serde_json::Value>,
) -> serde_json::Value {
    serde_json::json!({ "enum": ty, "variant": variant, "fields": fields })
}

fn collect(stmts: &[ast::UiStmt], out: &mut Vec<ast::Ident>) {
    for s in stmts {
        match &s.kind {
            ast::UiKind::Call(c) => {
                out.extend(c.anchor.clone());
                if let Some(b) = &c.block {
                    collect(b, out);
                }
            }
            ast::UiKind::For { body, .. } | ast::UiKind::Part { body, .. } => collect(body, out),
            ast::UiKind::If { then, els, .. } | ast::UiKind::IfLet { then, els, .. } => {
                collect(then, out);
                if let Some(e) = els {
                    collect(e, out);
                }
            }
            ast::UiKind::Match { arms, .. } => {
                for arm in arms {
                    collect(&arm.body, out);
                }
            }
            ast::UiKind::Let { .. }
            | ast::UiKind::State(_)
            | ast::UiKind::Fact { .. }
            | ast::UiKind::On { .. } => {}
        }
    }
}

/// The package `use <app>` imports among `available`: the one whose id it is, else the one published
/// under it before. An id a package still has as its own is that package's.
pub fn find_package<'a>(available: &'a [PackageMeta], app: &str) -> Option<&'a PackageMeta> {
    available
        .iter()
        .find(|m| m.app == app)
        .or_else(|| {
            available
                .iter()
                .find(|m| m.previously.iter().any(|old| old == app))
        })
        // The agent library ships with the compiler, as the standard library does: a package `use`s
        // it without it being one of the packages around it.
        .or_else(|| (app == crate::agent::APP).then(crate::agent::meta))
}
