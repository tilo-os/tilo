use super::{
    FieldInfo, Resolver, TypeInfo, id_of, is_type_former, name_case_ok, type_former_error,
};
use crate::ast::{self, Item, TypeExpr, TypeExprKind};
use crate::ids::IdsLock;
use crate::types::TypeKey;

/// The members every record has of its own, which no declared field may take their name of: a
/// read of one gives what the resource is, never a field (`expr.rs` reads `.id` as the record's
/// reference, and `.id()` calls it), so a field so named could never be read.
const RECORD_MEMBERS: [&str; 1] = ["id"];

/// The record member `field` would shadow, if it names one.
fn shadowed_member(field: &str) -> Option<&'static str> {
    RECORD_MEMBERS
        .iter()
        .copied()
        .find(|member| *member == field)
}

impl Resolver<'_> {
    pub(super) fn types(&mut self, module: &ast::Module, lock: &IdsLock) {
        let mut enums: Vec<&ast::EnumDecl> = Vec::new();
        for item in &module.items {
            let Item::Enum(e) = item else { continue };
            if !name_case_ok(&e.name.name, true) {
                self.err(
                    "E016",
                    e.name.span,
                    format!(
                        "enum names start with an uppercase letter; rename `{}`",
                        e.name.name
                    ),
                );
            }
            if is_type_former(&e.name.name) {
                let why = type_former_error(&e.name.name);
                self.err("E013", e.name.span, why);
                continue;
            }
            if !self.own_enums.insert(e.name.name.clone()) {
                self.err(
                    "E011",
                    e.name.span,
                    format!("the type `{}` is declared twice", e.name.name),
                );
                continue;
            }
            enums.push(e);
        }
        let mut decls: Vec<&ast::TypeDecl> = Vec::new();
        for item in &module.items {
            let Item::Type(t) = item else { continue };
            if !name_case_ok(&t.name.name, true) {
                self.err(
                    "E016",
                    t.name.span,
                    format!(
                        "type names start with an uppercase letter; rename `{}`",
                        t.name.name
                    ),
                );
            }
            if is_type_former(&t.name.name) {
                let why = type_former_error(&t.name.name);
                self.err("E013", t.name.span, why);
                continue;
            }
            if self.own_enums.contains(&t.name.name) || !self.own_types.insert(t.name.name.clone())
            {
                self.err(
                    "E011",
                    t.name.span,
                    format!("the type `{}` is declared twice", t.name.name),
                );
                continue;
            }
            decls.push(t);
        }
        for item in &module.items {
            let Item::Alias(a) = item else { continue };
            let name = &a.name.name;
            if !name_case_ok(name, true) {
                self.err(
                    "E016",
                    a.name.span,
                    format!("type names start with an uppercase letter; rename `{name}`"),
                );
            }
            if is_type_former(name) {
                let why = type_former_error(name);
                self.err("E013", a.name.span, why);
                continue;
            }
            if self.own_enums.contains(name)
                || self.own_types.contains(name)
                || self.own_aliases.contains_key(name)
            {
                self.err(
                    "E011",
                    a.name.span,
                    format!("the type `{name}` is declared twice"),
                );
                continue;
            }
            // A name names a type: a container is not a resource named so, and a `root` takes a record type with
            // fields.
            if let TypeExprKind::Generic(g, _) = &a.ty.kind
                && matches!(g.name.as_str(), "Collection" | "Set" | "Map")
            {
                self.err(
                    "E013",
                    a.ty.span,
                    format!(
                        "`{name}` would name a `{}`, and a name for a container is no resource; declare a record type that holds it (`type {name} {{ items: {}<...> }}`) and root that",
                        g.name, g.name
                    ),
                );
                continue;
            }
            self.own_aliases.insert(name.clone(), a.ty.clone());
        }
        for e in enums {
            self.enum_decl(e, lock);
        }
        let aliases: Vec<(String, TypeExpr)> = self
            .own_aliases
            .iter()
            .map(|(n, t)| (n.clone(), t.clone()))
            .collect();
        for (name, te) in aliases {
            let ty = self.alias_type(&name, &te);
            let key = TypeKey {
                app: self.env.app.clone(),
                name,
            };
            self.env.to_mut().aliases.push((key, ty));
        }
        for t in &decls {
            let mut fields: Vec<FieldInfo> = Vec::new();
            for f in &t.fields {
                if let Some(member) = shadowed_member(&f.name.name) {
                    self.err(
                        "E153",
                        f.name.span,
                        format!(
                            "`{}.{}` is a field, and `.{}` is the record's own {}: a read of it \
                             gives the record's reference, never this field. Name the field for \
                             what it holds — `run_id`, `remote_id` — and read that",
                            t.name.name, f.name.name, member, member
                        ),
                    );
                }
                if fields.iter().any(|x| x.name == f.name.name) {
                    self.err(
                        "E012",
                        f.name.span,
                        format!("`{}` already has a field `{}`", t.name.name, f.name.name),
                    );
                    continue;
                }
                fields.push(self.field(&t.name.name, f, lock));
            }
            let key = TypeKey {
                app: self.env.app.clone(),
                name: t.name.name.clone(),
            };
            // A preference is read from the settings service, which every device reads and
            // nobody writes unless a person sets it: it starts at its declared value, so what
            // the app shows before anyone changed it is what the app declared.
            if t.prefs {
                if !self.env.prefs.is_empty() {
                    self.err(
                        "E011",
                        t.name.span,
                        "a package declares its preferences once: an app has one section in the settings",
                    );
                }
                for f in &fields {
                    if f.default.is_none() {
                        self.err(
                            "E019",
                            t.name.span,
                            format!(
                                "the preference `{}` needs a default (`{}: {} = ...`): what every device shows before a person sets it",
                                f.name,
                                f.name,
                                f.ty.display(&self.env.app)
                            ),
                        );
                    }
                }
                self.env.to_mut().prefs.push(key.clone());
                self.env.to_mut().roots.push(key.clone());
            }
            let id = if t.prefs {
                // A preference is a reading, not a document of the app's: its id names it a
                // published resource ([`crate::meta::PackageMeta::prefs`]).
                format!("{}#{}", self.env.app, t.name.name)
            } else {
                id_of(lock, &t.name.name)
            };
            self.env.to_mut().types.push(TypeInfo {
                key,
                id,
                doc: t.doc.join("\n"),
                fields,
                search: crate::meta::SearchMeta::default(),
                origin: t.origin.as_ref().map(|o| o.name.clone()),
                title: t.title.as_ref().map(|title| title.field.name.clone()),
                untitled: t.untitled.as_ref().map(|u| u.words.clone()),
                label: t.label.clone(),
                noun: t.noun.clone(),
                readers: t.readers.as_ref().map(|r| r.rule.clone()),
                sealed: t.sealed,
                live: None,
            });
        }
        self.check_title(&decls);
        self.check_groups(&decls);
        self.check_untitled(&decls);
        self.check_readers(&decls);
        self.check_held_readers(&decls);
        self.check_origins(&decls);
        // Every type's fields are known: each one's search reads its own, and the enums.
        for t in decls {
            let Some(at) = self
                .env
                .types
                .iter()
                .position(|x| x.key.app == self.env.app && x.key.name == t.name.name)
            else {
                continue;
            };
            let search = crate::search::resolve(
                &self.env.types[at],
                t.search.as_ref(),
                &self.env,
                self.diags,
            );
            self.env.to_mut().types[at].search = search;
            if let Some(live) = &t.live {
                let live_meta = crate::search::live_pred(
                    &self.env.types[at],
                    &live.when,
                    &self.env,
                    self.diags,
                )
                .map(|when| crate::meta::LiveMeta {
                    when,
                    view: String::new(),
                });
                self.env.to_mut().types[at].live = live_meta;
            }
        }
    }
}
