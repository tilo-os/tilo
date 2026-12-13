//! A turn answers with the thing it worked on, shown live: a message referring to that document
//! beside its reply; or with a view it wrote over what the workspace keeps, sent into the
//! conversation through Chat's `send_view`, which each reader may add to their own views.
//!
//! The card stands in the reply after its body, which shows the document in its own app where
//! the reply is drawn and opens it: the person who asked sees the document
//! their agent wrote and works in it. The turn's action for it ([`super::turn_tools`]) takes
//! the thing by the path the model worked on it with and what its card is called, and nothing
//! else:
//!
//! - **Where it is shown is the turn's, never the model's.** It is the reply the turn writes;
//!   no argument names another place, and none names whose card it is.
//! - **Only what its person may read, and the one the turn worked on.** The path is read as
//!   the turn itself, by the turn's own reading tool in the turn's own session of its tools:
//!   the document that read resolved is the one the model's own calls of that path worked in,
//!   and a path the turn may not read names none.
//! - **It gives nobody anything.** A card is a reference, and each reader of the reply reads it
//!   with what they hold: one the workspace lets read the document sees it, anyone else reads
//!   only that something is there, never what it is called.

use serde_json::json;
use tilo_mcp::McpServer;
use tilo_reference::Embed as Reference;

#[cfg(test)]
use super::worked;
use super::{Reply, Turn, WorkspaceActionProvider};

/// The longest a view's source the model gives is taken, in bytes.
const MOST_SOURCE_BYTES: usize = 32 * 1024;

/// The longest a card's name the model gives is kept, in characters.
const MOST_TITLE_CHARS: usize = 120;

/// The kind a card of an app's document is shown under: a window of that app on it.
const WINDOW_KIND: &str = "tilo.window";

/// Whether `turn` answers with a reply that can carry a card: one made from an ask.
pub(super) fn answers_with_a_reply(turn: &Turn) -> bool {
    turn.ask.message().is_some()
}

/// The view the model wrote: what it is called, in one line, and its validated `.tl` source.
fn view_asked(title: &str, source: &str) -> Result<(String, String), String> {
    let source = source.trim();
    if source.is_empty() {
        return Err("`source` is the view, as text".to_owned());
    }
    if source.len() > MOST_SOURCE_BYTES {
        return Err(format!(
            "a view is at most {MOST_SOURCE_BYTES} bytes; this one is {}: write a smaller one",
            source.len()
        ));
    }
    validate_view_source(source)?;
    Ok((one_line(Some(title)).unwrap_or_default(), source.to_owned()))
}

/// Validate written `.tl` view source before posting so broken views are returned to the agent to
/// fix and retry instead of landing as broken cards in Chat.
///
/// Mirrors `tilolang::written::check_view_ui`'s structural (`E116`/`E117`), delimiter, and
/// removed-UI-primitive (`E096`) checks without pulling the compiler crate into `tilo-app-host`.
fn validate_view_source(source: &str) -> Result<(), String> {
    if source.starts_with("```") || source.ends_with("```") {
        return Err("Pass raw tilolang source without markdown code fences (```).".to_owned());
    }

    // Walk source tracking comments, string literals, delimiter balance, and top-level statements.
    let bytes = source.as_bytes();
    let mut i = 0;
    let mut line = 1usize;
    let mut stack: Vec<(char, usize)> = Vec::new();
    let mut top_level_lines: Vec<(usize, String)> = Vec::new();
    let mut current_top = String::new();
    let mut current_top_line = 1usize;
    let mut in_block_comment = false;

    while i < bytes.len() {
        let ch = source[i..].chars().next().unwrap_or('\0');
        let ch_len = ch.len_utf8();
        if in_block_comment {
            if ch == '\n' {
                line += 1;
            } else if ch == '*' && bytes.get(i + 1) == Some(&b'/') {
                in_block_comment = false;
                i += 2;
                continue;
            }
            i += ch_len;
            continue;
        }
        // Line comment.
        if ch == '/' && bytes.get(i + 1) == Some(&b'/') {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        // Block comment.
        if ch == '/' && bytes.get(i + 1) == Some(&b'*') {
            in_block_comment = true;
            i += 2;
            continue;
        }
        // String literal (supporting escapes and simple `{...}` interpolations).
        if ch == '"' {
            let start_line = line;
            i += 1;
            let mut interp_depth = 0usize;
            let mut closed = false;
            while i < bytes.len() {
                let c = source[i..].chars().next().unwrap_or('\0');
                let c_len = c.len_utf8();
                if c == '\n' {
                    line += 1;
                }
                if c == '\\' {
                    i += c_len;
                    if i < bytes.len() {
                        let next_c = source[i..].chars().next().unwrap_or('\0');
                        if next_c == '\n' {
                            line += 1;
                        }
                        i += next_c.len_utf8();
                    }
                    continue;
                }
                if c == '{' {
                    interp_depth += 1;
                } else if c == '}' && interp_depth > 0 {
                    interp_depth -= 1;
                } else if c == '"' && interp_depth == 0 {
                    i += 1;
                    closed = true;
                    break;
                }
                i += c_len;
            }
            if !closed {
                return Err(format!(
                    "Invalid tilolang view: unterminated string literal starting on line {start_line}."
                ));
            }
            continue;
        }
        if ch == '\n' {
            if stack.is_empty() && !current_top.trim().is_empty() {
                top_level_lines.push((current_top_line, std::mem::take(&mut current_top)));
            }
            line += 1;
            current_top_line = line;
            i += ch_len;
            continue;
        }
        if matches!(ch, '{' | '(' | '[') {
            if stack.is_empty() && !current_top.trim().is_empty() {
                top_level_lines.push((current_top_line, std::mem::take(&mut current_top)));
            }
            stack.push((ch, line));
            i += ch_len;
            continue;
        }
        if matches!(ch, '}' | ')' | ']') {
            let expected = match ch {
                '}' => '{',
                ')' => '(',
                ']' => '[',
                _ => '\0',
            };
            match stack.pop() {
                Some((open, _)) if open == expected => {}
                Some((open, open_line)) => {
                    return Err(format!(
                        "Invalid tilolang view: mismatched `{ch}` on line {line} (opened `{open}` on line {open_line})."
                    ));
                }
                None => {
                    return Err(format!(
                        "Invalid tilolang view: unexpected `{ch}` on line {line}."
                    ));
                }
            }
            if stack.is_empty() {
                current_top_line = line;
            }
            i += ch_len;
            continue;
        }
        if stack.is_empty() {
            if current_top.trim().is_empty() && !ch.is_whitespace() {
                current_top_line = line;
            }
            current_top.push(ch);
        }
        i += ch_len;
    }
    if in_block_comment {
        return Err("Invalid tilolang view: unterminated block comment `/*`.".to_owned());
    }
    if let Some((open, open_line)) = stack.pop() {
        return Err(format!(
            "Invalid tilolang view: unclosed `{open}` opened on line {open_line}."
        ));
    }
    if !current_top.trim().is_empty() {
        top_level_lines.push((current_top_line, current_top));
    }

    // Check top-level declarations (E116 / E117).
    let mut view_count = 0usize;
    let mut fn_count = 0usize;
    for (ln, stmt) in &top_level_lines {
        let trimmed = stmt.trim();
        if trimmed.is_empty() {
            continue;
        }
        if trimmed.starts_with("use ") {
            return Err(format!(
                "Invalid tilolang view (line {ln}, E116): a written view names no app with \
                 `use`: every installed app is in scope by its name already (`mail`, `tasks`)."
            ));
        }
        const FORBIDDEN: &[&str] = &[
            "app ",
            "type ",
            "enum ",
            "root ",
            "action ",
            "default view ",
            "row view ",
            "place view ",
            "scenario ",
            "primary ",
            "destructive ",
            "migration ",
            "initial ",
            "opened ",
        ];
        if let Some(kw) = FORBIDDEN.iter().find(|kw| trimmed.starts_with(*kw)) {
            return Err(format!(
                "Invalid tilolang view (line {ln}, E116): `{}` is not allowed here — a written \
                 view holds one `view` declaration and the `fn` helpers it calls; types, roots \
                 and actions belong to apps.",
                kw.trim()
            ));
        }
        if trimmed.starts_with("view ") {
            view_count += 1;
        } else if trimmed.starts_with("fn ") {
            fn_count += 1;
        }
    }
    if view_count > 1 {
        return Err(format!(
            "Invalid tilolang view (E117): a written view must contain exactly one `view` \
             declaration (found {view_count})."
        ));
    }
    if fn_count > 0 && view_count == 0 {
        return Err(
            "Invalid tilolang view (E117): a written view must declare one `view`, such as \
             `view summary() { ... }`."
                .to_owned(),
        );
    }

    // Check for removed UI primitives (E096) at statement starts (including inline `{ ... }` blocks).
    for (idx, raw_line) in source.lines().enumerate() {
        let trimmed = raw_line.trim_start();
        if trimmed.starts_with("//") {
            continue;
        }
        for segment in trimmed.split(['{', ';']) {
            let seg = segment.trim_start();
            for (removed, guidance) in [
                (
                    "heading(",
                    "`heading` is gone: use `ui.Text(x, role: .title)` or `ui.Section(\"Title\") { }`",
                ),
                (
                    "list_row(",
                    "`list_row` is now `row` inside a list or `ui.ListRow(...)`",
                ),
                ("column(", "`column` is `stack`: use `stack { ... }`"),
                ("column ", "`column` is `stack`: use `stack { ... }`"),
                ("card(", "bare `card` is gone: use `ui.Card(...) { ... }`"),
                ("card ", "bare `card` is gone: use `ui.Card { ... }`"),
            ] {
                if seg.starts_with(removed) || seg == removed.trim_end() {
                    return Err(format!(
                        "Invalid tilolang view (line {}, E096): {guidance}.",
                        idx + 1
                    ));
                }
            }
        }
    }
    Ok(())
}

/// What the model asked to show: the path it worked on the thing with, without an action, and
/// what its card is called, in one line: the first it gave, or the path.
fn asked(path: &str, title: Option<&str>) -> Result<(String, String), String> {
    let path = path.trim();
    if path.is_empty() || path.contains('#') {
        return Err("`path` names the thing you worked on, without an action".to_owned());
    }
    let title = one_line(title).unwrap_or_else(|| path.chars().take(MOST_TITLE_CHARS).collect());
    Ok((path.to_owned(), title))
}

/// The first line of `text` that says something, within [`MOST_TITLE_CHARS`].
fn one_line(text: Option<&str>) -> Option<String> {
    let line = text?.lines().map(str::trim).find(|line| !line.is_empty())?;
    Some(line.chars().take(MOST_TITLE_CHARS).collect())
}

/// The card of the document `document` of `app`: a window of that app on it. An app's own
/// document of the workspace has no id of its own, and is named by its app. Tilolang resources
/// carry the `tl:<app>:<doc>` prefix required by `tilolang_runtime::rich::resource_id`.
fn card((app, document): (&str, &str)) -> Reference {
    let prefix = format!("tl:{app}:");
    let id = if document.is_empty() {
        app.to_owned()
    } else if document.starts_with(&prefix) {
        document.to_owned()
    } else {
        super::triggered::published(app, document)
    };
    let mut reference = Reference::resource(app, WINDOW_KIND, &id);
    if let Reference::Resource(at) = &mut reference
        && !document.is_empty()
    {
        let raw = document.strip_prefix(&prefix).unwrap_or(document);
        at.record = Some(raw.to_owned());
    }
    reference
}

impl Reply {
    /// Answer with the view the model wrote, on the turn's reply: what the model reads back,
    /// and whether it failed. Nothing the model says names the reply or whose view it is.
    pub(super) async fn view(&self, title: &str, source: &str) -> (String, bool) {
        let (title, source) = match view_asked(title, source) {
            Ok(asked) => asked,
            Err(why) => return (why, true),
        };
        match self.send_view(&title, &source).await {
            Ok(Some(message_id)) => (
                format!(
                    "The view goes with your reply as `{message_id}`, for everyone who reads it \
                     to add to their own views (you can edit it in place later with \
                     `rewrite_view` using `message: \"{message_id}\"`). Now say in a sentence or \
                     two what it shows."
                ),
                false,
            ),
            Ok(None) => (
                "The view goes with your reply, for everyone who reads it to add to their own \
                 views. Now say in a sentence or two what it shows."
                    .to_owned(),
                false,
            ),
            Err(why) => (format!("The view was not posted: {why}"), true),
        }
    }

    /// Rewrite an existing view message in place after validating the updated `.tl` source.
    pub(super) async fn rewrite_view(
        &self,
        message: &str,
        title: Option<&str>,
        source: &str,
    ) -> (String, bool) {
        let message = message.trim();
        if message.is_empty() || message.contains('#') {
            return (
                "`message` must be the Chat message id returned by `answer_with_view`".to_owned(),
                true,
            );
        }
        let chat_prefix = format!("tl:{}:", super::CHAT);
        let published = if message.starts_with("tl:") {
            if !message.starts_with(&chat_prefix) || message.len() == chat_prefix.len() {
                return (
                    format!(
                        "`message` must name a Chat message (`{chat_prefix}<id>`), not `{message}`"
                    ),
                    true,
                );
            }
            message.to_owned()
        } else {
            super::triggered::published(super::CHAT, message)
        };
        let (clean_title, source) = match view_asked(title.unwrap_or_default(), source) {
            Ok(asked) => asked,
            Err(why) => return (why, true),
        };
        let next_title = (!clean_title.is_empty()).then_some(clean_title.as_str());
        match self
            .rewrite_view_message(&published, next_title, &source)
            .await
        {
            Ok(()) => (
                format!("Updated the view in place (`{published}`). Now say briefly what changed."),
                false,
            ),
            Err(why) => (format!("The view was not updated: {why}"), true),
        }
    }

    /// Show the thing the model worked on live in the turn's reply, as a card of its own: what
    /// the model reads back, and whether it failed. Nothing the model says names where it is
    /// shown or whose card it is.
    pub(super) async fn document(
        &self,
        tools: &McpServer<WorkspaceActionProvider>,
        path: &str,
        title: Option<&str>,
    ) -> (String, bool) {
        let (path, title) = match asked(path, title) {
            Ok(asked) => asked,
            Err(why) => return (why, true),
        };
        let (app, document) = match read_as_the_turn(tools, &path).await {
            Ok(read) => read,
            Err(why) => return (format!("The document was not shown: {why}"), true),
        };
        match self.show(&title, &card((&app, &document))).await {
            Ok(()) => (
                "It is shown live in your reply, in its own app: the person sees it change \
                 and opens it there to work in it. Now say in a sentence what it is."
                    .to_owned(),
                false,
            ),
            Err(why) => (format!("The document was not shown: {why}"), true),
        }
    }
}

/// The app and the document of it that `path` names, read as the turn itself: by the turn's
/// own reading tool in the turn's own session `tools`, which resolves the path as it did for
/// the model's own calls. A path the turn may not read names none. Nor does one whose read
/// resolved no document of the app it names: the session then still holds the document of an
/// earlier call, which is not shown under another thing's name.
async fn read_as_the_turn(
    tools: &McpServer<WorkspaceActionProvider>,
    path: &str,
) -> Result<(String, String), String> {
    let reading = json!({"path": path, "max_chars": 200});
    let read = tilo_agent_turn::Tools::call(tools, "tilo_read", reading).await;
    if read.is_error {
        return Err(read.text);
    }
    tools
        .acted()
        .await
        .map(|acted| (acted.app, acted.record))
        .filter(|(app, _)| names_app(path, app))
        .ok_or_else(|| format!("`{path}` names no document of an app the workspace keeps"))
}

/// Strip markdown syntax, block-kind tags, and trailing anchors from a single heading/content line.
#[cfg(test)]
#[must_use]
#[allow(
    clippy::too_many_lines,
    reason = "markdown line normalization helper exercised by unit tests"
)]
pub fn strip_markdown_line(mut line: &str) -> String {
    const KINDS: &[&str] = &[
        "",
        "x",
        "heading",
        "h1",
        "h2",
        "h3",
        "h4",
        "h5",
        "h6",
        "paragraph",
        "quote",
        "blockquote",
        "callout",
        "bullet",
        "numbered",
        "todo",
        "check",
        "checkbox",
        "checklist",
        "list",
        "code",
        "title",
        "subtitle",
        "section",
    ];
    let is_anchor = |t: &str| {
        t.strip_prefix('^').is_some_and(|r| {
            r.len() >= 2
                && r.bytes().next().is_some_and(|b| b.is_ascii_lowercase())
                && r.bytes().all(|b| {
                    b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-')
                })
        })
    };
    loop {
        line = line.trim_end();
        if let Some((h, inner)) = line.strip_suffix('}').and_then(|s| s.rsplit_once("{#"))
            && !inner.is_empty()
            && !inner.contains(['{', '}'])
        {
            line = h;
            continue;
        }
        if let Some((h, tail)) = line.rsplit_once(char::is_whitespace)
            && is_anchor(tail)
        {
            line = h;
            continue;
        }
        if is_anchor(line) {
            return String::new();
        }
        break;
    }
    loop {
        let s = line.trim_start();
        if let Some((tag, after)) = s.strip_prefix('[').and_then(|r| r.split_once(']'))
            && (after.is_empty() || after.starts_with(char::is_whitespace))
            && KINDS.contains(&tag.trim().to_ascii_lowercase().as_str())
        {
            line = after;
            continue;
        }
        if let Some(rest) = s.strip_prefix('>').or_else(|| {
            ["- ", "* ", "+ ", "• "]
                .iter()
                .find_map(|p| s.strip_prefix(p))
        }) {
            line = rest;
            continue;
        }
        if s.starts_with('#') {
            let after = s.trim_start_matches('#');
            if after.is_empty() || after.starts_with(char::is_whitespace) {
                line = after;
                continue;
            }
        }
        let digits = s.trim_start_matches(|c: char| c.is_ascii_digit());
        if digits.len() < s.len()
            && let Some(rest) = digits
                .strip_prefix(". ")
                .or_else(|| digits.strip_prefix(") "))
        {
            line = rest;
            continue;
        }
        line = s.trim_end_matches('#').trim();
        break;
    }
    let (mut out, mut rest) = (String::with_capacity(line.len()), line);
    while let Some((before, after_open)) = rest.split_once('[') {
        out.push_str(before);
        if let Some((label, after_close)) = after_open
            .split_once("](")
            .and_then(|(l, m)| m.split_once(')').map(|(_, r)| (l, r)))
        {
            out.push_str(label);
            rest = after_close;
        } else {
            out.push('[');
            rest = after_open;
        }
    }
    out.push_str(rest);
    out.replace("**", "")
        .replace("__", "")
        .replace("~~", "")
        .replace(['`', '*'], "")
}

/// Derive a clean human display title from `read_text`, falling back to humanized `app`.
#[cfg(test)]
#[must_use]
pub fn fallback_title(app: &str, read_text: &str) -> String {
    const META: &[&str] = &[
        "name",
        "rows",
        "kind",
        "path",
        "id",
        "cursor",
        "fields",
        "columns",
        "total",
        "count",
        "page",
        "next_cursor",
    ];
    let pinned_marker = format!("@{}:", super::RESOURCE_PROVIDER);
    let mut in_fence = false;
    for raw in read_text.lines() {
        let sanitized = worked::sanitize_line(raw);
        let t = sanitized.trim();
        if t.starts_with("```") || t.starts_with("~~~") {
            in_fence = !in_fence;
            continue;
        }
        let is_rule = t
            .chars()
            .all(|c| matches!(c, '-' | '*' | '_') || c.is_whitespace())
            && t.chars().filter(|c| matches!(c, '-' | '*' | '_')).count() >= 3;
        let is_meta = t
            .split_once(':')
            .is_some_and(|(k, _)| META.contains(&k.trim().to_ascii_lowercase().as_str()));
        if in_fence
            || t.is_empty()
            || t == "(empty)"
            || t.starts_with("[untrusted:")
            || t.starts_with("… ")
            || t.starts_with(['{', '}', '|'])
            || (t.starts_with('[') && t.ends_with(']'))
            || is_rule
            || is_meta
        {
            continue;
        }
        let cleaned = worked::sanitize_title(&strip_markdown_line(t));
        if !cleaned.is_empty()
            && !cleaned.contains(&pinned_marker)
            && !cleaned.contains(":uuid:")
            && cleaned.chars().any(char::is_alphanumeric)
        {
            return cleaned;
        }
    }
    let words: Vec<String> = app
        .rsplit('.')
        .next()
        .unwrap_or(app)
        .trim()
        .split(['-', '_'])
        .filter(|p| !p.is_empty())
        .map(|p| {
            let mut ch = p.chars();
            ch.next().map_or_else(String::new, |f| {
                format!("{}{}", f.to_uppercase(), ch.as_str().to_lowercase())
            })
        })
        .collect();
    if words.is_empty() {
        "Document".to_owned()
    } else {
        words.join(" ")
    }
}

#[cfg(test)]
fn path_instance(path: &str) -> Option<&str> {
    path.split('/')
        .next()
        .unwrap_or(path)
        .rsplit_once('@')
        .map(|(_, i)| i.trim())
}

/// Whether `path` matches `(app, document)` — verifying pinned record ids when `@record:...` is
/// present.
#[cfg(test)]
#[must_use]
pub fn matches_path(path: &str, app: &str, document: &str) -> bool {
    if !names_app(path, app) {
        return false;
    }
    let Some(instance) = path_instance(path) else {
        return true;
    };
    super::is_resource_provider(instance)
        && super::resource_parts(instance).is_some_and(|(a, d)| a == app && d == document)
}

/// Whether `path` begins with the app whose id is `app`, as a model writes one: the last part
/// of its id, in any case, with whatever it puts between the words (`word-processor`,
/// `word_processor`, `Word Processor`).
fn names_app(path: &str, app: &str) -> bool {
    let letters = |text: &str| -> String {
        text.chars()
            .filter(char::is_ascii_alphanumeric)
            .map(|c| c.to_ascii_lowercase())
            .collect()
    };
    let named = path.split(['/', '@']).next().unwrap_or_default();
    let last = app.rsplit('.').next().unwrap_or(app);
    !named.is_empty() && (letters(named) == letters(last) || letters(named) == letters(app))
}

#[cfg(test)]
mod tests {
    use super::{MOST_SOURCE_BYTES, Reference, asked, card, names_app, view_asked};

    /// A view is taken by its source and a title as its first line; a document by its path
    /// without an action, called by the path where no title is given.
    #[test]
    fn a_view_and_a_document_are_taken_by_what_the_model_gave() {
        let source = "view open() { text(\"3\") }";
        assert_eq!(
            view_asked("\n Open \nissues", source),
            Ok(("Open".to_owned(), source.to_owned()))
        );
        assert!(view_asked("Open", " ").is_err());
        assert!(view_asked("", &"x".repeat(MOST_SOURCE_BYTES + 1)).is_err());
        // Broken tilolang views are rejected before posting so the agent can fix and retry.
        for bad in [
            "```tl\nview open() { text(\"3\") }\n```",
            "use so.tilo.tasks as tasks\nview open() { text(\"3\") }",
            "type Foo { x: Int }\nview open() { text(\"3\") }",
            "view a() { text(\"1\") }\nview b() { text(\"2\") }",
            "fn helper() -> Int { 1 }",
            "view open() { text(\"unterminated) }",
            "view open() { stack { text(\"missing brace\") }",
            "view open() { column { text(\"old prim\") } }",
        ] {
            assert!(
                view_asked("Broken", bad).is_err(),
                "expected err for: {bad}"
            );
        }
        assert_eq!(
            asked(" word-processor ", None),
            Ok(("word-processor".to_owned(), "word-processor".to_owned()))
        );
        assert!(asked("word-processor#open", Some("Poem")).is_err());
        assert!(asked(" ", None).is_err());
    }

    /// A card names the document of the app it shows with the `tl:<app>:<doc>` prefix required
    /// by `rich::resource_id`, and an app's own document of the workspace by the app.
    #[test]
    fn a_card_names_the_document_it_shows() {
        let Reference::Resource(at) = card(("so.tilo.word-processor", "poem")) else {
            panic!("a card names a resource");
        };
        assert_eq!(at.app, "so.tilo.word-processor");
        assert_eq!(at.record.as_deref(), Some("poem"));
        assert_eq!(at.reference.id, "tl:so.tilo.word-processor:poem");
        // Idempotent when already prefixed.
        let Reference::Resource(at) =
            card(("so.tilo.word-processor", "tl:so.tilo.word-processor:poem"))
        else {
            panic!("a card names a resource");
        };
        assert_eq!(at.record.as_deref(), Some("poem"));
        assert_eq!(at.reference.id, "tl:so.tilo.word-processor:poem");
        let Reference::Resource(at) = card(("so.tilo.word-processor", "")) else {
            panic!("a card names a resource");
        };
        assert_eq!(at.record, None);
        assert_eq!(at.reference.id, "so.tilo.word-processor");
    }

    /// A path names the app of the document it is shown as, however a model writes the app.
    #[test]
    fn a_document_is_shown_only_under_a_path_that_names_its_app() {
        let app = "so.tilo.word-processor";
        for path in [
            "word-processor",
            "word_processor",
            "Word Processor",
            "word-processor/Poem",
            "word-processor@2/Poem",
            "so.tilo.word-processor",
        ] {
            assert!(names_app(path, app), "{path}");
        }
        for path in [
            "notes",
            "tilo.events/events",
            "",
            "/word-processor",
            "processor",
        ] {
            assert!(!names_app(path, app), "{path:?}");
        }
    }

    #[test]
    fn fallback_title_strips_markdown_and_matches_pinned_paths() {
        let app = "so.tilo.word-processor";
        for (a, raw, want) in [
            (
                app,
                "[untrusted: x]\n# Quarterly Plan {#blk_1}\nBody",
                "Quarterly Plan",
            ),
            ("so.tilo.notes", "- [ ] milk ^b1", "milk"),
            (app, "**Q4** `Plan` [docs](https://tilo.so)", "Q4 Plan docs"),
            (app, "rows: 3\n```\n# No\n```\n---\n## Real", "Real"),
            (app, "(empty)", "Word Processor"),
        ] {
            assert_eq!(super::fallback_title(a, raw), want, "{raw:?}");
        }
        let pinned = super::worked::document_path(app, "uuid:aaa");
        assert!(super::matches_path(&pinned, app, "uuid:aaa"));
        assert!(!super::matches_path(&pinned, app, "uuid:bbb"));
    }
}
