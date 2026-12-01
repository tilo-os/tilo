//! What a walk of the tree answers, as types: a listing, a resource read and an action's answer.
//! Every way in answers through them (MCP's typed answers, the REST API, the command line), and
//! the REST API's description is made from the same types, so the two cannot differ.
//!
//! Fields an app types itself (a resource's fields, an action's result) are JSON as the app
//! gives them; their types are the app's surface.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Map, Value};

/// Why a walk did not answer: its stable code, what a program branches on, and its words.
#[derive(Clone, Debug, Default, Serialize, Deserialize, JsonSchema)]
pub struct Refused {
    pub code: String,
    pub message: String,
}

/// `value` as `T` answers it: the fields `T` names, in its shape.
///
/// # Errors
/// `value` is not of `T`'s shape, which is the host's fault, not the caller's.
pub fn typed<T: DeserializeOwned + Serialize>(value: Value) -> Result<Value, String> {
    let typed: T = serde_json::from_value(value).map_err(|error| error.to_string())?;
    serde_json::to_value(typed).map_err(|error| error.to_string())
}

/// One parameter of an action, as its app publishes it.
#[derive(Clone, Debug, Default, Serialize, Deserialize, JsonSchema)]
pub struct Param {
    pub name: String,
    /// `text`, `integer`, `number`, `boolean`, `object`, `array`, `resource`,
    /// `datetime` or `secret`.
    pub ty: String,
    #[serde(default)]
    pub required: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub choices: Option<Vec<Value>>,
    /// The JSON schema of the value, where the app gives one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schema: Option<Value>,
    /// Whether it is what a person types to run it, the action's one entry field.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub entry: bool,
    /// Whether `null` is a value it takes.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub nullable: bool,
}

/// An action a resource offers.
#[derive(Clone, Debug, Default, Serialize, Deserialize, JsonSchema)]
pub struct ActionRow {
    pub id: String,
    pub label: String,
    /// What it does, where its app says, when the one action is asked for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default)]
    pub params: Vec<Param>,
    /// `read`, `undoable` or `outside`: what running it may reach.
    pub kind: String,
    /// What it shows of the state it acts on, where it shows any: what a setter's field holds
    /// now (`Dark` beside an appearance's `set-mode`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub now: Option<String>,
    /// The JSON schema of what it answers, where it declares one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
}

/// What a row a listing does not speak for is: a resource of its own, read.
const fn a_resource() -> bool {
    true
}

/// One row of a listing: a resource under the path listed, or an app.
#[derive(Clone, Debug, Default, Serialize, Deserialize, JsonSchema)]
pub struct Row {
    pub path: String,
    pub name: String,
    /// The resource's own id, which names it whatever else is titled the same.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// The app's stable key for it, the name its actions answer it by.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    pub label: String,
    /// The app's type of it, or `app`.
    pub kind: String,
    /// Whether a query with this row as its parent answers rows the workspace
    /// holds now. An app holding no document here says no, though listing it
    /// would start it on a new one; a walk reads what is there and starts
    /// nothing.
    #[serde(default)]
    pub has_children: bool,
    /// Whether a read answers the row as a resource of its own. A row that is
    /// only a place inside it (an option or a choice, like a reading font or a
    /// built-in folder) is part of what lists it and is never read alone; a
    /// listing that does not say is read as it always was, every row read.
    #[serde(default = "a_resource")]
    pub reads: bool,
    /// The ids of the actions it offers, each described once in the
    /// listing's `kinds` under the row's `kind`.
    #[serde(default)]
    pub actions: Vec<String>,
    /// For an app: `running`, `service` or `installed`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
    /// For an app: the people whose window in front of them is one of its.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub works_in_it: Vec<String>,
    /// Whether another row of the listing is titled the same, so the row's own id tells them
    /// apart.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub shared: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, JsonSchema)]
pub struct Listing {
    /// The path listed; `apps` for the apps.
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    pub rows: Vec<Row>,
    /// The actions of the resource listed.
    #[serde(default)]
    pub actions: Vec<ActionRow>,
    /// The actions the rows offer, once for each kind of row: a row names
    /// those it offers by id.
    #[serde(default)]
    pub kinds: std::collections::BTreeMap<String, Vec<ActionRow>>,
    /// Passed back as `cursor` for the rest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
    /// How many entries follow this page; `None` when the directory was not read to its end, so
    /// the count is unknown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub left: Option<usize>,
    /// The services of the app that could not be read: the listing holds what the others
    /// publish.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unread: Vec<UnreadService>,
}

/// A service of an app a listing could not read, and why.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct UnreadService {
    pub service: String,
    pub error: String,
}

impl UnreadService {
    /// The services `unread` names, each with why it could not be read.
    #[must_use]
    pub fn all(unread: &[(String, String)]) -> Vec<Self> {
        unread
            .iter()
            .map(|(service, error)| Self {
                service: service.clone(),
                error: error.clone(),
            })
            .collect()
    }
}

/// A list of what a resource holds, one entry of it.
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct Child {
    /// The list it is in.
    pub list: String,
    pub name: String,
    /// The key a read takes it by.
    pub item: String,
    pub path: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct Resource {
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// The app's own fields, with its own types.
    #[serde(default)]
    pub fields: Map<String, Value>,
    #[serde(default)]
    pub children: Vec<Child>,
    /// The app's cursor for the next page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
    /// For an app: its id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app: Option<String>,
    /// For an app: its surface in the form it is kept by
    /// (`collab_types::surface::canonical`), what types are generated from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surface: Option<String>,
    /// For an app: its surface's version, `<app>@<digest>`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surface_version: Option<String>,
}

impl Resource {
    /// `value`, an app's read or an action's output, read at `path`: a list whose every entry
    /// names an item and a title, or holds a collection's row (`{id, value}`), is children, and
    /// the rest is fields.
    #[must_use]
    pub fn of(value: &Value, path: &str, kind: Option<&str>) -> Self {
        let published = value.get("kind").and_then(Value::as_str);
        let mut fields = value.as_object().cloned().unwrap_or_default();
        let mut children = Vec::new();
        let mut whole = Vec::new();
        for (list, entries) in &fields {
            let Value::Array(entries) = entries else {
                continue;
            };
            let named: Vec<Child> = entries
                .iter()
                .filter_map(|entry| child(list, entry, published))
                .collect();
            if !named.is_empty() && named.len() == entries.len() {
                whole.push(list.clone());
            }
            children.extend(named);
        }
        for list in whole {
            fields.remove(&list);
        }
        for child in &mut children {
            child.path = format!("{path}/{}", super::path_name(&child.item));
        }
        Self {
            path: path.to_owned(),
            kind: kind.or(published).map(str::to_owned),
            fields,
            children,
            cursor: next_cursor(value),
            app: None,
            surface: None,
            surface_version: None,
        }
    }
}

/// `entry`, an entry of the list `list` a read answers, as the child it names: a listing's row
/// (`{item, title}`), or a collection's row (`{id, value}`, the value as the model writes it),
/// whose id is the item's own and whose name is the title, name, label or text its value
/// carries, else the id's last step. A collection's item is addressed by the resource id its
/// collection publishes it under (`chat.messages/messages/m1`), which is what a read or an
/// action takes.
fn child(list: &str, entry: &Value, kind: Option<&str>) -> Option<Child> {
    let row = |item: String, name: String| Child {
        list: list.to_owned(),
        name,
        path: String::new(),
        item,
    };
    // A collection's entry holds its item's id and value and nothing else, and the read names
    // the collection's kind, which the item's address is built from.
    let collection_row = entry.as_object().is_some_and(|fields| {
        fields.len() == 2 && fields.contains_key("id") && fields.contains_key("value")
    });
    if let (true, Some(kind), Some(id), Some(value)) = (
        collection_row,
        kind,
        entry.get("id").and_then(Value::as_str),
        entry.get("value"),
    ) {
        let named = ["title", "name", "label", "text"]
            .iter()
            .find_map(|key| value.get(*key).and_then(Value::as_str))
            .map(|text| text.lines().next().unwrap_or(text).trim())
            .filter(|name| !name.is_empty());
        let tail = id.rsplit('/').next().unwrap_or(id).to_owned();
        return Some(row(
            format!("{kind}/{list}/{id}"),
            named.unwrap_or(&tail).to_owned(),
        ));
    }
    let item = entry.get("item").and_then(Value::as_str)?;
    let name = ["title", "name", "label"]
        .iter()
        .find_map(|key| entry.get(*key).and_then(Value::as_str))?;
    Some(row(item.to_owned(), name.to_owned()))
}

/// The output's cursor to continue a read from, when the app gave one.
fn next_cursor(value: &Value) -> Option<String> {
    let found = ["nextCursor", "next_cursor"]
        .iter()
        .find_map(|key| value.get(*key))?;
    match found {
        Value::String(text) if !text.is_empty() => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    }
}

/// What the person is asked before an action runs.
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct Ask {
    /// Where the person answers it, when a page for it exists.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

/// An action's answer, and an invocation's.
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct ActionAnswer {
    /// `ok`, `pending` or `cancelled`. (A failure is the error shape.)
    pub status: String,
    /// The invocation: what `…/invocations/{invocation}` follows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub invocation: Option<String>,
    /// The action at the resource it resolved to, `app/resource#action`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// The action's output, as the app typed it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    /// The resources it touched.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub resources: Vec<String>,
    /// What it made, each with its id and the address it is published under:
    /// every item a write of several made, not only the first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub made: Vec<Made>,
    /// The link to the record it changed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
    /// Every record it changed, once each.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<String>,
    /// What actually ran, when the person changed the arguments first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edited_by_person: Option<Value>,
    /// What the person is being asked, while it waits for them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ask: Option<Ask>,
    /// What was undone, for an undo.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub undone: Option<Value>,
}

/// An item a write made: its id, and the address it is published under.
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct Made {
    pub id: String,
    pub address: String,
}
