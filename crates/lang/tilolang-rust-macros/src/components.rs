//! `tilolang_rust::ui`'s builders, one per component of the toolkit's catalogue
//! (`tilo_ui_graph`'s `components.json`), written as the crate is built: a prop, an event, a part
//! or a binding the catalogue does not declare does not compile, and one it gains is there the
//! next build.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use tilo_ui_graph::component::{Catalogue, Description, EnumDescription, Type};

/// What every builder has already, which no prop, part or event may be called.
const BUILDER: [&str; 5] = ["new", "keyed", "bind", "child", "children"];

/// What `tilolang_rust::ui` itself calls a type, which no choice or set of cases may be called.
const UI: [&str; 12] = [
    "Node", "Prop", "Words", "Say", "Viewed", "Field", "Bound", "Run", "Arg", "Moment", "Picture",
    "Value",
];

/// A value's type as Rust gives it: the parameter, how the JSON value is made from it, and
/// whether the parameter is a resource the view shows (`&Viewed<T>`), generic in its type.
struct Setter {
    param: String,
    value: &'static str,
    viewed: bool,
}

/// A list of values each a `Prop` is made from, as a prop holds it.
const LIST: &str = "Prop(Value::Array(VALUE.into_iter().map(|item| Prop::from(item).0).collect()))";

/// What the catalogue's props name, as the builders are written: its choices by name with their
/// cases, and the sets of cases a prop holds (a chart's series), which get a type of their own.
struct Names<'a> {
    choices: BTreeMap<String, Vec<String>>,
    cases: BTreeMap<String, &'a EnumDescription>,
    enums: &'a [EnumDescription],
}

fn camel(name: &str) -> String {
    let mut out = String::new();
    let mut upper = true;
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(if upper { c.to_ascii_uppercase() } else { c });
            upper = false;
        } else {
            upper = true;
        }
    }
    if out.starts_with(|c: char| c.is_ascii_digit()) {
        out.insert(0, 'N');
    }
    out
}

fn ident(name: &str) -> String {
    if syn::parse_str::<syn::Ident>(name).is_ok() {
        name.to_owned()
    } else {
        format!("r#{name}")
    }
}

impl Names<'_> {
    /// How Rust gives a value of `ty`, if it does: words (text a person reads, unless `data`),
    /// text, numbers, flags, icons, choices, moments, pictures, a resource the view shows, a set
    /// of cases (a chart's series), and lists of them. A person, a file or rich text a view
    /// hands in from what only tilolang has.
    fn setter(&mut self, ty: &Type, data: bool) -> Result<Option<Setter>, String> {
        let plain = |param: &str, value: &'static str| {
            Ok(Some(Setter {
                param: param.to_owned(),
                value,
                viewed: false,
            }))
        };
        match ty {
            Type::Text if !data => {
                plain("impl Into<Words>", "Prop::from(Into::<Words>::into(VALUE))")
            }
            Type::Text | Type::Icon => plain(
                "impl Into<String>",
                "Prop::from(Into::<String>::into(VALUE))",
            ),
            Type::Bool => plain("bool", "Prop::from(VALUE)"),
            Type::Int => plain("i64", "Prop::from(VALUE)"),
            Type::Float => plain("f64", "Prop::from(VALUE)"),
            Type::Time => plain("Moment", "Prop::from(VALUE)"),
            Type::Picture => plain("Picture", "Prop::from(VALUE)"),
            Type::Resource => Ok(Some(Setter {
                param: "&Viewed<T>".to_owned(),
                value: "Prop::place(VALUE)",
                viewed: true,
            })),
            Type::Option(inner) => self.setter(inner, data),
            Type::Choice { name, cases } => {
                let held = self
                    .choices
                    .entry(name.clone())
                    .or_insert_with(|| cases.clone());
                if held != cases {
                    return Err(format!("the choice `{name}` has two sets of cases"));
                }
                Ok(Some(Setter {
                    param: name.clone(),
                    value: "Prop::from(VALUE.as_str())",
                    viewed: false,
                }))
            }
            Type::Cases { name } => Ok(self.cases(name)?.then(|| Setter {
                param: name.clone(),
                value: "Prop::from(VALUE)",
                viewed: false,
            })),
            Type::List(item) => {
                let (item, value) = match &**item {
                    Type::Text | Type::Icon => (
                        "impl Into<String>".to_owned(),
                        "Prop(Value::Array(VALUE.into_iter().map(|item| Prop::from(Into::<String>::into(item)).0).collect()))",
                    ),
                    Type::Bool => ("bool".to_owned(), LIST),
                    Type::Int => ("i64".to_owned(), LIST),
                    Type::Float => ("f64".to_owned(), LIST),
                    Type::Time => ("Moment".to_owned(), LIST),
                    Type::Cases { name } if self.cases(name)? => (name.clone(), LIST),
                    _ => return Ok(None),
                };
                Ok(Some(Setter {
                    param: format!("impl IntoIterator<Item = {item}>"),
                    value,
                    viewed: false,
                }))
            }
            _ => Ok(None),
        }
    }

    /// Whether Rust gives a case of the set `name`: every field each case needs is one it gives.
    fn cases(&mut self, name: &str) -> Result<bool, String> {
        if self.cases.contains_key(name) {
            return Ok(true);
        }
        let enums = self.enums;
        let Some(set) = enums.iter().find(|set| set.name == name) else {
            return Err(format!(
                "the catalogue names the set of cases `{name}` but declares none"
            ));
        };
        for case in &set.cases {
            for field in &case.fields {
                if field.default.is_none() && self.setter(&field.ty, false)?.is_none() {
                    return Ok(false);
                }
            }
        }
        self.cases.insert(name.to_owned(), set);
        Ok(true)
    }
}

/// The type of the field a binding of `ty` shows and writes; a number binds any number field.
const fn bound(ty: &Type) -> Option<&'static str> {
    match ty {
        Type::Text => Some("String"),
        Type::Bool => Some("bool"),
        Type::Float => Some("V"),
        _ => None,
    }
}

fn doc(out: &mut String, indent: &str, text: &str) {
    for line in text.lines() {
        if line.is_empty() {
            let _ = writeln!(out, "{indent}///");
        } else {
            let _ = writeln!(out, "{indent}/// {line}");
        }
    }
}

/// The builder's methods for what `c` holds and runs: its parts, its events and its binding.
fn controls(
    setters: &mut String,
    c: &Description,
    method: &mut impl FnMut(String) -> Result<String, String>,
) -> Result<(), String> {
    for part in &c.parts {
        doc(setters, "    ", &part.doc);
        if part.default {
            let _ = writeln!(
                setters,
                "    pub fn child(mut self, child: impl Into<Node>) -> Self {{\n        self.node = self.node.child(child);\n        self\n    }}\n"
            );
            doc(setters, "    ", &part.doc);
            let _ = writeln!(
                setters,
                "    pub fn children<C: Into<Node>>(mut self, children: impl IntoIterator<Item = C>) -> Self {{\n        self.node = self.node.children(children);\n        self\n    }}\n"
            );
        } else {
            let fn_name = method(part.name.clone())?;
            let _ = writeln!(
                setters,
                "    pub fn {fn_name}(mut self, child: impl Into<Node>) -> Self {{\n        self.node = self.node.part({:?}, child);\n        self\n    }}\n",
                part.name
            );
        }
    }
    for event in &c.events {
        let fn_name = method(format!("on_{}", event.name.replace(['-', '.'], "_")))?;
        doc(setters, "    ", &event.doc);
        let _ = writeln!(
            setters,
            "    pub fn {fn_name}(mut self, run: Run) -> Self {{\n        self.node = self.node.run({:?}, &run);\n        self\n    }}\n",
            event.name
        );
    }
    if let Some(binding) = c.bindings.first()
        && let Some(field) = bound(&binding.ty)
    {
        doc(setters, "    ", &binding.doc);
        let generic = if field == "V" { "<V>" } else { "" };
        let _ = writeln!(
            setters,
            "    pub fn bind{generic}(mut self, field: &Bound<{field}>) -> Self {{\n        self.node = self.node.bind(field);\n        self\n    }}\n"
        );
    }
    Ok(())
}

/// One argument of a function that takes a value: the parameter, written with its type, the
/// generic it brings (`T0: ` nothing, for a resource the view shows), and its JSON value.
fn param(name: &str, set: &Setter, generics: &mut Vec<String>) -> (String, String) {
    let param = ident(name);
    let ty = if set.viewed {
        let generic = format!("T{}", generics.len());
        let ty = set.param.replace('T', &generic);
        generics.push(generic);
        ty
    } else {
        set.param.clone()
    };
    (format!("{param}: {ty}"), set.value.replace("VALUE", &param))
}

fn generics(generics: &[String]) -> String {
    if generics.is_empty() {
        String::new()
    } else {
        format!("<{}>", generics.join(", "))
    }
}

/// The builder of `c`. Every prop a component requires is one Rust gives.
fn component(out: &mut String, c: &Description, names: &mut Names<'_>) -> Result<(), String> {
    let name = &c.name;
    let mut taken: Vec<String> = BUILDER.iter().map(|s| (*s).to_owned()).collect();
    let mut method = |wanted: String| {
        if taken.contains(&wanted) {
            return Err(format!(
                "`{name}`: `{wanted}` names two things its builder has"
            ));
        }
        taken.push(wanted.clone());
        Ok(ident(&wanted))
    };
    let mut new_params = Vec::new();
    let mut new_generics = Vec::new();
    let mut new_body = String::new();
    let mut setters = String::new();
    let mut unset = Vec::new();
    for prop in &c.props {
        let prop_name = &prop.name;
        let Some(set) = names.setter(&prop.ty, prop.data)? else {
            if prop.required {
                return Err(format!(
                    "`{name}` requires `{prop_name}`, a value a Rust view does not give"
                ));
            }
            unset.push(format!("`{prop_name}`"));
            continue;
        };
        if prop.required {
            let (param, value) = param(prop_name, &set, &mut new_generics);
            new_params.push(param);
            let _ = writeln!(
                new_body,
                "        node.props.insert({prop_name:?}.to_owned(), {value}.0);"
            );
            continue;
        }
        let fn_name = method(prop_name.clone())?;
        let mut held = Vec::new();
        let (param, value) = param(prop_name, &set, &mut held);
        doc(&mut setters, "    ", &prop.doc);
        let _ = writeln!(
            setters,
            "    pub fn {fn_name}{}(mut self, {param}) -> Self {{\n        self.node.props.insert({prop_name:?}.to_owned(), {value}.0);\n        self\n    }}\n",
            generics(&held)
        );
    }
    controls(&mut setters, c, &mut method)?;

    doc(out, "", &c.doc);
    if !unset.is_empty() {
        let _ = writeln!(
            out,
            "///\n/// A Rust view does not give {} (a person, a file, rich text): a tilolang view does.",
            unset.join(", ")
        );
    }
    let _ = writeln!(
        out,
        "#[derive(Clone, Debug, PartialEq)]\n#[must_use]\npub struct {name} {{\n    node: Node,\n}}\n\nimpl {name} {{\n    /// A new `ui.{name}`.\n    pub fn new{}({}) -> Self {{",
        generics(&new_generics),
        new_params.join(", ")
    );
    if new_body.is_empty() {
        let _ = writeln!(
            out,
            "        Self {{\n            node: Node::new(\"ui.{name}\"),\n        }}\n    }}\n"
        );
    } else {
        let _ = writeln!(
            out,
            "        let mut node = Node::new(\"ui.{name}\");\n{new_body}        Self {{ node }}\n    }}\n"
        );
    }
    let _ = writeln!(
        out,
        "    /// What tells it from its siblings when the view is drawn again.\n    pub fn keyed(mut self, key: impl Into<String>) -> Self {{\n        self.node = self.node.keyed(key);\n        self\n    }}\n"
    );
    out.push_str(&setters);
    let _ = writeln!(
        out,
        "}}\n\nimpl From<{name}> for Node {{\n    fn from(built: {name}) -> Self {{\n        built.node\n    }}\n}}\n"
    );
    Ok(())
}

/// The type of the set of cases `set`, as a prop holds one: a constructor for each case, taking
/// the fields it needs, and a method for each field a case may leave at its default.
fn cases(out: &mut String, set: &EnumDescription, names: &mut Names<'_>) -> Result<(), String> {
    let name = &set.name;
    doc(out, "", &set.doc);
    let _ = writeln!(
        out,
        "#[derive(Clone, Debug, PartialEq)]\n#[must_use]\npub struct {name} {{\n    case: &'static str,\n    fields: JsonMap<String, Value>,\n}}\n\nimpl {name} {{"
    );
    // A case named as its set is the set's one way to be made (`Series::new`).
    let constructor = |case: &str| {
        if case.replace('_', "") == name.to_lowercase() {
            "new".to_owned()
        } else {
            case.to_owned()
        }
    };
    let constructors: Vec<String> = set.cases.iter().map(|case| case.name.clone()).collect();
    let mut taken: Vec<String> = constructors.clone();
    for case in &set.cases {
        let mut params = Vec::new();
        let mut held = Vec::new();
        let mut body = String::new();
        for field in case.fields.iter().filter(|field| field.default.is_none()) {
            let set = names.setter(&field.ty, false)?.ok_or_else(|| {
                format!(
                    "`{name}.{}` takes `{}`, which Rust does not give",
                    case.name, field.name
                )
            })?;
            let (param, value) = param(&field.name, &set, &mut held);
            params.push(param);
            let _ = writeln!(
                body,
                "        fields.insert({:?}.to_owned(), {value}.0);",
                field.name
            );
        }
        doc(out, "    ", &case.doc);
        let _ = writeln!(
            out,
            "    pub fn {}{}({}) -> Self {{\n        #[allow(unused_mut, reason = \"a case may need no field\")]\n        let mut fields = JsonMap::new();\n{body}        Self {{\n            case: {:?},\n            fields,\n        }}\n    }}\n",
            ident(&constructor(&case.name)),
            generics(&held),
            params.join(", "),
            case.name
        );
    }
    for case in &set.cases {
        for field in case.fields.iter().filter(|field| field.default.is_some()) {
            if taken.contains(&field.name) && !constructors.contains(&field.name) {
                continue;
            }
            let method = if constructors.contains(&field.name) {
                format!("with_{}", field.name)
            } else {
                field.name.clone()
            };
            if taken.contains(&method) {
                continue;
            }
            taken.push(method.clone());
            taken.push(field.name.clone());
            let Some(set) = names.setter(&field.ty, false)? else {
                continue;
            };
            let mut held = Vec::new();
            let (param, value) = param(&field.name, &set, &mut held);
            doc(out, "    ", &field.doc);
            let _ = writeln!(
                out,
                "    pub fn {}{}(mut self, {param}) -> Self {{\n        self.fields.insert({:?}.to_owned(), {value}.0);\n        self\n    }}\n",
                ident(&method),
                generics(&held),
                field.name
            );
        }
    }
    let _ = writeln!(
        out,
        "}}\n\nimpl From<{name}> for Prop {{\n    fn from(built: {name}) -> Self {{\n        Self(serde_json::json!({{ \"case\": built.case, \"of\": {name:?}, \"fields\": built.fields }}))\n    }}\n}}\n"
    );
    Ok(())
}

/// The builders, as Rust source.
pub fn written(catalogue: &Catalogue) -> Result<String, String> {
    let mut names = Names {
        choices: BTreeMap::new(),
        cases: BTreeMap::new(),
        enums: &catalogue.enums,
    };
    let mut body = String::new();
    for c in &catalogue.components {
        component(&mut body, c, &mut names)?;
    }
    let mut out = String::new();
    let sets: Vec<&EnumDescription> = names.cases.values().copied().collect();
    for set in sets {
        cases(&mut out, set, &mut names)?;
    }
    let taken =
        |name: &str| catalogue.components.iter().any(|c| c.name == name) || UI.contains(&name);
    for name in names.cases.keys() {
        if taken(name) {
            return Err(format!("the set of cases `{name}` is named as a component"));
        }
    }
    for (name, cases) in &names.choices {
        if taken(name) || names.cases.contains_key(name) {
            return Err(format!("the choice `{name}` is named as a component"));
        }
        let _ = writeln!(
            out,
            "/// What a `{name}` prop holds.\n#[derive(Clone, Copy, Debug, PartialEq, Eq)]\npub enum {name} {{"
        );
        for case in cases {
            let _ = writeln!(out, "    /// `{case}`.\n    {},", camel(case));
        }
        let _ = writeln!(
            out,
            "}}\n\nimpl {name} {{\n    /// The case's name, as the toolkit reads it.\n    #[must_use]\n    pub const fn as_str(self) -> &'static str {{\n        match self {{"
        );
        for case in cases {
            let _ = writeln!(out, "            Self::{} => {case:?},", camel(case));
        }
        let _ = writeln!(out, "        }}\n    }}\n}}\n");
    }
    out.push_str(&body);
    Ok(out)
}
