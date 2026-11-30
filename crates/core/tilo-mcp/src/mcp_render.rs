//! The text an agent reads: how a read, an action and its answer render.
use super::*;

/// A cursor [`read_cursor`] issued, taken apart: the characters already
/// answered and the app's cursor for the page they are in. `None` for a
/// cursor of the app's own.
pub(super) fn parse_read_cursor(cursor: &str) -> Option<(usize, Option<String>)> {
    let rest = cursor.strip_prefix(READ_CURSOR)?;
    let (answered, app_cursor) = match rest.split_once('+') {
        Some((answered, app_cursor)) => (
            answered,
            Some(app_cursor.to_owned()).filter(|cursor| !cursor.is_empty()),
        ),
        None => (rest, None),
    };
    Some((answered.parse().ok()?, app_cursor))
}

/// Drop the first `answered` characters of `text`, and the line break the
/// cut before them stopped at. How many characters went.
pub(super) fn skip_answered(text: &mut String, answered: usize) -> usize {
    if answered == 0 {
        return 0;
    }
    let mut end = text
        .char_indices()
        .nth(answered)
        .map_or(text.len(), |(at, _)| at);
    let mut skipped = text.get(..end).map_or(0, |head| head.chars().count());
    if text.get(end..).is_some_and(|rest| rest.starts_with('\n')) {
        end = end.saturating_add(1);
        skipped = skipped.saturating_add(1);
    }
    text.replace_range(..end, "");
    skipped
}

/// What a read of `output` answers: its text from character `already` on,
/// cut at `max_chars` with the cursor for the rest, else ending in the app's
/// cursor for its next page (`app_cursor`) when it gave one.
pub(super) fn read_answer(
    read: &Resource,
    already: usize,
    app_cursor: Option<&str>,
    max_chars: Option<usize>,
) -> String {
    let mut text = render(read);
    let skipped = skip_answered(&mut text, already);
    let limit = max_chars.unwrap_or(READ_CHARS).clamp(200, 200_000);
    let cut = cut_at_line(&mut text, limit);
    if let Some(left) = cut {
        let cursor = read_cursor(skipped.saturating_add(text.chars().count()), app_cursor);
        let _ = write!(text, "\n… {left} more characters: cursor \"{cursor}\"");
    }
    if let Some(cursor) = read.cursor.as_ref().filter(|_| cut.is_none()) {
        let _ = write!(text, "\n… more: cursor \"{cursor}\"");
    }
    if text.is_empty() {
        text.push_str("(empty)");
    }
    text
}

pub(super) fn first_sentence(text: &str) -> String {
    let text = text.trim();
    let sentence = text
        .split_once(". ")
        .map_or(text, |(first, _)| first)
        .trim_end_matches('.');
    if sentence.chars().count() <= DESCRIPTION_CHARS {
        sentence.to_owned()
    } else {
        let head: String = sentence.chars().take(DESCRIPTION_CHARS).collect();
        format!("{}…", head.trim_end())
    }
}

pub(super) fn short(text: &str, chars: usize) -> String {
    if text.chars().count() <= chars {
        return text.to_owned();
    }
    let head: String = text.chars().take(chars).collect();
    format!("{}…", head.trim_end())
}

/// `(p, q?, kind:a|b)`, from the action's declared parameters.
pub(super) fn params_line(params: &[tilo_actions::ActionParam]) -> String {
    if params.is_empty() {
        return String::new();
    }
    let params = params.iter().map(param_line).collect::<Vec<_>>().join(", ");
    format!("({params})")
}

/// One parameter as its declaration writes it: its name, `?` when optional, its choices or its
/// type where it is not text, and the range its schema names.
fn param_line(param: &tilo_actions::ActionParam) -> String {
    let mut text = param.name.to_string();
    if !param.required {
        text.push('?');
    }
    if !param.choices.is_empty() {
        let choices = param
            .choices
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>();
        text.push(':');
        text.push_str(&choices.join("|"));
    } else if param.ty != tilo_actions::ParamType::Text {
        text.push(':');
        text.push_str(param.ty.label());
    }
    if let Some(range) = param.schema.as_deref().and_then(page::range) {
        text.push(' ');
        text.push_str(&range);
    }
    if param.schema.is_some()
        && matches!(
            param.ty,
            tilo_actions::ParamType::Object | tilo_actions::ParamType::Array
        )
    {
        text.push('*');
    }
    text
}

/// What an action's declaration says an agent should know before calling it: its risk when it
/// is more than low, and why it cannot run now.
fn risk_note(action: &ActionDescriptor) -> String {
    match page::risk_note(&action.contract) {
        Some(note) => format!(" [{note}]"),
        None => String::new(),
    }
}

/// One action in a listing, as a program calls it (`session.show_overview()  Show the
/// overview`), or as the API's own tools take it (`#rename(value)  Rename note`) where no
/// program can, with what it shows of the state it acts on (`#set-mode(value)  Style  now
/// Dark`): a setter says what its setting holds.
pub(super) fn action_line(action: &ActionDescriptor, called: Option<&str>) -> String {
    let mut line = called.map_or_else(
        || format!("#{}{}", action.address.action, params_line(&action.params)),
        str::to_owned,
    );
    let label = action.action_label.trim();
    if !label.is_empty() && !label.eq_ignore_ascii_case(&action.address.action.replace('-', " ")) {
        let _ = write!(line, "  {}", short(label, LABEL_CHARS));
    }
    if let Some(now) = action
        .state
        .badge
        .as_deref()
        .map(str::trim)
        .filter(|now| !now.is_empty())
    {
        let _ = write!(line, "  now {}", short(now, LABEL_CHARS));
    }
    line.push_str(&risk_note(action));
    line
}

/// The whole of one action: what it does and what it takes, and how a program calls it.
pub(super) fn action_page(path: &str, action: &ActionDescriptor, called: Option<&str>) -> String {
    let mut page = format!("{path}#{}", action.address.action);
    if let Some(call) = called {
        let _ = write!(page, "\n{call}");
    }
    let label = action.action_label.trim();
    if !label.is_empty() {
        let _ = write!(page, "  {label}");
    }
    page.push_str(&risk_note(action));
    if let Some(description) = action
        .description
        .as_deref()
        .filter(|text| !text.is_empty())
    {
        let _ = write!(page, "\n{}", first_sentence(description));
    }
    if let Some(writes) = action.writes() {
        let _ = write!(page, "\n{writes}");
    }
    if action.params.is_empty() {
        page.push_str("\nno parameters");
    }
    for param in &action.params {
        let _ = write!(page, "\n  {}", param_line(param));
        let description = param.description.trim();
        if !description.is_empty() && !description.eq_ignore_ascii_case(param.name.as_ref()) {
            let _ = write!(page, " — {}", first_sentence(description));
        }
        if let Some(shape) = written_as(param) {
            let _ = write!(page, "\n    written as {shape}");
        }
    }
    page
}

/// How the value of a structured parameter is written, where its declaration says so: what the
/// star after an object or a list stands for.
fn written_as(param: &tilo_actions::ActionParam) -> Option<String> {
    matches!(
        param.ty,
        tilo_actions::ParamType::Object | tilo_actions::ParamType::Array
    )
    .then(|| param.declared_shape())
    .flatten()
}

/// Whether `value` is empty of meaning: null, an empty string, array or
/// object.
pub(super) fn is_blank(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::String(text) => text.is_empty(),
        Value::Array(items) => items.is_empty(),
        Value::Object(fields) => fields.is_empty(),
        _ => false,
    }
}

/// `value` as compact JSON, without the nulls and empty containers that say
/// nothing.
pub(super) fn strip_blank(value: &Value) -> Value {
    match value {
        Value::Object(fields) => Value::Object(
            fields
                .iter()
                .map(|(key, item)| (key.clone(), strip_blank(item)))
                .filter(|(_, item)| !is_blank(item))
                .collect(),
        ),
        Value::Array(items) => Value::Array(items.iter().map(strip_blank).collect()),
        other => other.clone(),
    }
}

/// One block of a document as a markdown line ending in its `{#id}`.
pub(super) fn block_line(block: &Value) -> Option<String> {
    let text = block
        .get("text")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let id = block.get("id").and_then(Value::as_str)?;
    let kind = block.get("kind");
    let level = |name: &str| {
        kind.and_then(|kind| kind.get(name))
            .and_then(Value::as_u64)
            .map(|level| usize::try_from(level).unwrap_or(0).min(12))
    };
    let indent = |level: usize| "  ".repeat(level);
    let line = if let Some(heading) = level("heading") {
        format!("{} {text} ^{id}", "#".repeat(heading.clamp(1, 6)))
    } else if let Some(depth) = level("bullet") {
        format!("{}- {text} ^{id}", indent(depth))
    } else if let Some(depth) = level("numbered") {
        format!("{}1. {text} ^{id}", indent(depth))
    } else if let Some(depth) = level("checklist") {
        let done = kind
            .and_then(|kind| kind.get("done"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        format!(
            "{}- [{}] {text} ^{id}",
            indent(depth),
            if done { 'x' } else { ' ' }
        )
    } else if kind.is_some_and(|kind| kind.get("code").is_some()) {
        let language = kind
            .and_then(|kind| kind.get("code"))
            .and_then(Value::as_str)
            .unwrap_or_default();
        format!("```{language} ^{id}\n{text}\n```")
    } else {
        match kind.and_then(Value::as_str) {
            Some("quote") => format!("> {text} ^{id}"),
            Some("divider") => format!("--- ^{id}"),
            _ => format!("{text} ^{id}"),
        }
    };
    Some(line)
}

/// What a read answers as text: its markdown stays markdown, a document's blocks become
/// markdown with their ids, children become a list, and anything else compact JSON.
pub(super) fn render(read: &Resource) -> String {
    let markdown = read
        .fields
        .get("markdown")
        .or_else(|| {
            read.fields
                .get("content")
                .and_then(|content| content.get("markdown"))
        })
        .and_then(Value::as_str);
    if let Some(markdown) = markdown {
        // A note's read keeps its title beside its body.
        return match read.fields.get("title").and_then(Value::as_str) {
            Some(title) if read.fields.contains_key("markdown") => format!("# {title}\n{markdown}"),
            _ => markdown.to_owned(),
        };
    }
    if let Some(Value::Array(blocks)) = read.fields.get("blocks") {
        let lines: Vec<String> = blocks.iter().filter_map(block_line).collect();
        if !lines.is_empty() || blocks.is_empty() {
            let mut text = String::new();
            if let Some(title) = read.fields.get("title").and_then(Value::as_str) {
                let _ = writeln!(text, "# {title}");
            }
            text.push_str(&lines.join("\n"));
            return text;
        }
    }
    if let Some(list) = children_list(read) {
        return list;
    }
    strip_blank(&Value::Object(read.fields.clone())).to_string()
}

/// The children, one line each under the list they are in: the name and the item to read it by.
fn children_list(read: &Resource) -> Option<String> {
    let mut text = String::new();
    let mut list = None;
    for child in &read.children {
        if list != Some(&child.list) {
            let _ = writeln!(text, "{}:", child.list);
            list = Some(&child.list);
        }
        let _ = writeln!(text, "  {}  ({})", child.name, child.item);
    }
    (!text.is_empty()).then(|| text.trim_end().to_owned())
}

/// What an app's read or an action's output is, as the least text that says it.
pub(super) fn render_value(value: &Value) -> String {
    match value {
        Value::Object(_) => render(&Resource::of(value, "", None)),
        Value::Null => String::new(),
        other => strip_blank(other).to_string(),
    }
}
