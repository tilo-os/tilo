//! The tools this server offers an agent, as their definitions: what a
//! listing of its tools answers.

use super::{Value, json};

/// The agent tools, built once.
pub(crate) fn tool_definitions() -> &'static [Value] {
    static TOOLS: std::sync::LazyLock<Vec<Value>> = std::sync::LazyLock::new(tools);
    &TOOLS
}

/// What `tilo_do` says of waiting where a call that names no wait is answered `pending`.
const PENDING_BY_DEFAULT: &str = "past wait_ms (default 5000), `pending <id>`";
/// What it says on a turn's own server, which holds such a call until its action has ended.
const HELD_UNTIL_ENDED: &str = "held until done (or `asked`); set wait_ms for long runs";

/// `tools` as a server tells them that holds a call until its action has ended.
pub(crate) fn held_until_ended(tools: &mut [Value]) {
    for tool in tools {
        if let Some(description) = tool.get_mut("description")
            && let Some(told) = description.as_str()
            && told.contains(PENDING_BY_DEFAULT)
        {
            *description = told.replace(PENDING_BY_DEFAULT, HELD_UNTIL_ENDED).into();
        }
    }
}

/// `tools` as a server tells them whose calls that name no wait are held for `wait` at most:
/// what its callers read, rather than the default it does not keep.
pub(crate) fn holding_calls_for(tools: &mut [Value], wait: std::time::Duration) {
    let told_of_it = format!(
        "past wait_ms (default {}), `pending <id>`",
        wait.as_millis()
    );
    for tool in tools {
        if let Some(description) = tool.get_mut("description")
            && let Some(told) = description.as_str()
            && told.contains(PENDING_BY_DEFAULT)
        {
            *description = told.replace(PENDING_BY_DEFAULT, &told_of_it).into();
        }
    }
}

fn tools() -> Vec<Value> {
    let s = json!({"type":"string"});
    let i = json!({"type":"integer"});
    let b = json!({"type":"boolean"});
    let sa = json!({"type":"array","items":s});
    let read = json!({"readOnlyHint":true});
    let call = json!({"type":"object","properties":{"path":s,"args":{"type":"object"}},"required":["path"]});
    [
        (
            "tilo_ls",
            "List apps (no path), resources/actions (`notes`, `notes/Todo`), or action params (`notes/Todo#rename`).",
            json!({"path":s,"paths":sa,"kind":{"enum":["resources","actions"]},"limit":i,"cursor":s}),
            &[][..],
            Some(read.clone()),
        ),
        (
            "tilo_read",
            "Read text/markdown with block ids (`^id`). `paths`<=8. `max_chars` and `read+` cursors (including find previews) page text only. Structured reads return the full app page and use its cursor.",
            json!({"path":s,"paths":sa,"cursor":s,"max_chars":i}),
            &[][..],
            Some(read.clone()),
        ),
        (
            "tilo_do",
            "Run `path`+`args` or sequential `calls` (chain `$1.<field>`, `$prev.<field>`). `ok`/`failed`; past wait_ms (default 5000), `pending <id>`.",
            json!({"path":s,"args":{"type":"object"},"calls":{"type":"array","items":call},"wait_ms":i,"invocation_id":s}),
            &[][..],
            None,
        ),
        (
            "tilo_link",
            "Member link to `path` (mode: app|desktop).",
            json!({"path":s,"mode":{"enum":["app","desktop"]}}),
            &["path"][..],
            Some(read.clone()),
        ),
        (
            "tilo_view",
            "Read UI tree for `path` (controls+actions). `picture:true` adds PNG.",
            json!({"path":s,"picture":b,"scale":{"type":"number"}}),
            &["path"][..],
            Some(read.clone()),
        ),
        (
            "tilo_find",
            "Search workspace (`read:1..5` inlines hits; filters: `in:here`, `after:`, `before:`).",
            json!({"query":s,"app":s,"limit":i,"read":i}),
            &["query"][..],
            Some(read),
        ),
        (
            "tilo",
            "Run tilolang program (persistent lets/refs; `undo`, `undo task`, `history task`).",
            json!({"program":s}),
            &["program"][..],
            Some(json!({"destructiveHint":true})),
        ),
        (
            "tilo_watch",
            "Long-poll since `cursor` (default wait_ms 25000). `path` scopes change events only. Caller invocations, presence and workspace state can also wake the watch.",
            json!({"cursor":s,"path":s,"wait_ms":i}),
            &[][..],
            Some(json!({"readOnlyHint":true})),
        ),
        (
            "tilo_ask",
            "Ask user to pick from `choices` (not approvals/secrets).",
            json!({"question":s,"choices":sa,"wait_ms":i}),
            &["question", "choices"][..],
            Some(json!({"destructiveHint":false})),
        ),
        (
            "tilo_status",
            "Check/cancel/undo invocation (omit id for session list).",
            json!({"invocation_id":s,"cancel":b,"undo":b}),
            &[][..],
            Some(json!({"destructiveHint":false,"idempotentHint":true})),
        ),
    ]
    .into_iter()
    .map(|(name, description, properties, required, annotations)| {
        let mut schema = serde_json::Map::new();
        schema.insert("type".into(), json!("object"));
        schema.insert("properties".into(), properties);
        if !required.is_empty() {
            schema.insert("required".into(), json!(required));
        }

        let mut tool = serde_json::Map::new();
        tool.insert("name".into(), json!(name));
        tool.insert("description".into(), json!(description));
        tool.insert("inputSchema".into(), Value::Object(schema));
        if let Some(annotations) = annotations {
            tool.insert("annotations".into(), annotations);
        }
        Value::Object(tool)
    })
    .collect()
}

/// A tool an earlier client still names, as the tool that does it now: its name and arguments.
/// None is listed, so a model sees one set; a client written against the earlier names is
/// answered by the tool each maps to. Instances addressed by peer have no address now: a path
/// names what they had.
pub(crate) fn earlier_tool(
    name: &str,
    args: &Value,
) -> Result<Option<(&'static str, Value)>, String> {
    let text = |field: &str| {
        args.get(field)
            .and_then(Value::as_str)
            .filter(|text| !text.is_empty())
    };
    if args.get("peer_id").is_some() {
        return Err(format!(
            "{name}: peer_id is gone; name the app (app_id) or a path, as tilo_ls lists them"
        ));
    }
    // An app's resource, as a path: `app.<id>` of the workspace is the app itself.
    let path = |resource: Option<&str>| match (text("app_id"), resource) {
        (_, Some(resource)) if resource.starts_with("app.") => {
            resource.strip_prefix("app.").map(str::to_owned)
        }
        (Some(app), Some(resource)) => Some(format!("{app}/{resource}")),
        (app, resource) => app.or(resource).map(str::to_owned),
    };
    let action = |resource: Option<&str>, action: Option<&str>| match (path(resource), action) {
        (Some(path), Some(action)) => Ok(format!("{path}#{action}")),
        _ => Err(format!("{name}: name resource and action")),
    };
    let tool = match name {
        "tilo_cancel" => (
            "tilo_status",
            json!({"invocation_id": args.get("invocation_id"), "cancel": true}),
        ),
        "tilo_list_apps" if args.get("after_peer").is_some() => {
            return Err(
                "tilo_list_apps: after_peer is gone; tilo_ls pages the apps with cursor".into(),
            );
        }
        "tilo_list_apps" => ("tilo_ls", json!({"limit": args.get("max_results")})),
        "tilo_resolve" => (
            "tilo_ls",
            json!({"path": action(text("resource"), text("action"))?}),
        ),
        "tilo_query" => match text("needle") {
            Some(needle) => (
                "tilo_find",
                json!({"query": needle, "app": text("app_id"), "limit": args.get("max_results")}),
            ),
            None => (
                "tilo_ls",
                json!({"path": path(text("parent_resource")), "cursor": args.get("cursor"), "limit": args.get("max_results")}),
            ),
        },
        "tilo_invoke" => {
            let calls = match args.get("calls").and_then(Value::as_array) {
                Some(calls) => Some(
                    calls
                        .iter()
                        .map(|call| {
                            let field = |field: &str| call.get(field).and_then(Value::as_str);
                            Ok(json!({"path": action(field("resource"), field("action"))?, "args": call.get("arguments").cloned().unwrap_or_else(|| json!({}))}))
                        })
                        .collect::<Result<Vec<_>, String>>()?,
                ),
                None => None,
            };
            let (path, arguments) = if calls.is_some() {
                (None, None)
            } else {
                let arguments = args.get("arguments").cloned().unwrap_or_else(|| json!({}));
                (
                    Some(action(text("resource"), text("action"))?),
                    Some(arguments),
                )
            };
            (
                "tilo_do",
                json!({"path": path, "args": arguments, "calls": calls,
                    "invocation_id": args.get("invocation_id"), "wait_ms": args.get("wait_ms")}),
            )
        }
        _ => return Ok(None),
    };
    // What the earlier tool left unnamed stays unnamed: the tool it maps to takes no nulls.
    let (name, mut called) = tool;
    if let Some(fields) = called.as_object_mut() {
        fields.retain(|_, value| !value.is_null());
    }
    Ok(Some((name, called)))
}
