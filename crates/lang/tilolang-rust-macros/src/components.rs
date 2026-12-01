//! `tilolang_rust::ui`'s builders, one per component of the toolkit's catalogue
//! (`tilo_ui_graph`'s `components.json`), written as the crate is built: a prop, an event, a part
//! or a binding the catalogue does not declare does not compile, and one it gains is there the
//! next build.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use tilo_ui_graph::component::{Catalogue, Description, Type};

/// What every builder has already, which no prop, part or event may be called.
const BUILDER: [&str; 5] = ["new", "keyed", "bind", "child", "children"];

/// What `tilolang_rust::ui` itself calls a type, which no choice may be called.
const UI: [&str; 9] = [
    "Node", "Prop", "Words", "Say", "Viewed", "Field", "Bound", "Run", "Arg",
];

/// A prop's type as Rust sets it: the parameter, and how the prop's value is made from it.
struct Setter {
    param: String,
    value: &'static str,
}

/// A list of flags or numbers, as a prop holds it.
const LIST: &str = "Prop(Value::Array(VALUE.into_iter().map(|item| Prop::from(item).0).collect()))";

/// The choices the catalogue's props name, by name: their cases.
type Choices = BTreeMap<String, Vec<String>>;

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

/// The setter for a prop of `ty`, if Rust sets one: words (text a person reads, unless the prop
/// is `data`), text, numbers, flags, icons, choices and lists of them. The rest (resources,
/// people, pictures, moments, a chart's series) a view hands in from what only tilolang has yet.
fn setter(ty: &Type, data: bool, choices: &mut Choices) -> Result<Option<Setter>, String> {
    let scalar = |param: &str, value: &'static str| {
        Ok(Some(Setter {
            param: param.to_owned(),
            value,
        }))
    };
    match ty {
        Type::Text if !data => scalar("impl Into<Words>", "Prop::from(Into::<Words>::into(VALUE))"),
        Type::Text | Type::Icon => {
            scalar("impl Into<String>", "Prop::from(Into::<String>::into(VALUE))")
        }
        Type::Bool => scalar("bool", "Prop::from(VALUE)"),
        Type::Int => scalar("i64", "Prop::from(VALUE)"),
        Type::Float => scalar("f64", "Prop::from(VALUE)"),
        Type::Option(inner) => setter(inner, data, choices),
        Type::Choice { name, cases } => {
            let held = choices.entry(name.clone()).or_insert_with(|| cases.clone());
            if held != cases {
                return Err(format!("the choice `{name}` has two sets of cases"));
            }
            Ok(Some(Setter {
                param: name.clone(),
                value: "Prop::from(VALUE.as_str())",
            }))
        }
        Type::List(item) => {
            let (item, value) = match **item {
                Type::Text | Type::Icon => (
                    "impl Into<String>",
                    "Prop(Value::Array(VALUE.into_iter().map(|item| Prop::from(Into::<String>::into(item)).0).collect()))",
                ),
                Type::Bool => ("bool", LIST),
                Type::Int => ("i64", LIST),
                Type::Float => ("f64", LIST),
                _ => return Ok(None),
            };
            Ok(Some(Setter {
                param: format!("impl IntoIterator<Item = {item}>"),
                value,
            }))
        }
        _ => Ok(None),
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

/// The builder of `c`, or none when a prop it requires is one Rust does not set yet.
fn component(out: &mut String, c: &Description, choices: &mut Choices) -> Result<bool, String> {
    let name = &c.name;
    for prop in &c.props {
        if prop.required && setter(&prop.ty, true, &mut Choices::new())?.is_none() {
            return Ok(false);
        }
    }
    let mut taken: Vec<String> = BUILDER.iter().map(|s| (*s).to_owned()).collect();
    let mut method = |wanted: String| {
        if taken.contains(&wanted) {
            return Err(format!("`{name}`: `{wanted}` names two things its builder has"));
        }
        taken.push(wanted.clone());
        Ok(ident(&wanted))
    };
    let mut new_params = Vec::new();
    let mut new_body = String::new();
    let mut setters = String::new();
    let mut unset = Vec::new();
    for prop in &c.props {
        let prop_name = &prop.name;
        let Some(set) = setter(&prop.ty, prop.data, choices)? else {
            unset.push(format!("`{prop_name}`"));
            continue;
        };
        let param = ident(prop_name);
        let value = set.value.replace("VALUE", &param);
        if prop.required {
            new_params.push(format!("{param}: {}", set.param));
            let _ = writeln!(
                new_body,
                "        node.props.insert({prop_name:?}.to_owned(), {value}.0);"
            );
            continue;
        }
        let fn_name = method(prop_name.clone())?;
        doc(&mut setters, "    ", &prop.doc);
        let _ = writeln!(
            setters,
            "    pub fn {fn_name}(mut self, {param}: {}) -> Self {{\n        self.node.props.insert({prop_name:?}.to_owned(), {value}.0);\n        self\n    }}\n",
            set.param
        );
    }
    controls(&mut setters, c, &mut method)?;

    doc(out, "", &c.doc);
    if !unset.is_empty() {
        let _ = writeln!(
            out,
            "///\n/// A Rust view does not set {} yet.",
            unset.join(", ")
        );
    }
    let _ = writeln!(
        out,
        "#[derive(Clone, Debug, PartialEq)]\n#[must_use]\npub struct {name} {{\n    node: Node,\n}}\n\nimpl {name} {{\n    /// A new `ui.{name}`.\n    pub fn new({}) -> Self {{",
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
    Ok(true)
}

/// The builders, as Rust source.
pub fn written(catalogue: &Catalogue) -> Result<String, String> {
    let mut choices = Choices::new();
    let mut body = String::new();
    let mut not_yet = Vec::new();
    for c in &catalogue.components {
        if !component(&mut body, c, &mut choices)? {
            not_yet.push(format!("`{}`", c.name));
        }
    }
    let mut out = format!(
        "/// The components with no builder: a view hands them values only tilolang has yet (a \
         moment, a picture, a chart's series).\npub const NOT_YET: &[&str] = &[{}];\n\n",
        not_yet.join(", ").replace('`', "\"")
    );
    for (name, cases) in &choices {
        if catalogue.components.iter().any(|c| c.name == *name) || UI.contains(&name.as_str()) {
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
