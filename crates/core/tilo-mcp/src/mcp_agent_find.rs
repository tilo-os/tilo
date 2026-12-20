//! What an agent's `find` answers, and the path it names each result by: the
//! shell's one search, then every hit's path built the way `tilo_ls` writes it.

use super::*;
use tilo_actions::remote::ActionCallError;
use tilo_actions::tree::{FoundPaths, split_reference};
use tilo_workspace_records::search::{
    FOUND_APP, FOUND_FILE, FOUND_HOME_FILE, FOUND_HOME_FOLDER, FOUND_SETTINGS, Found, SearchAction,
    Within, found, request,
};

/// A record can also publish the documents of a dependency. A scoped hit must
/// belong to the requested app as well as being published by it.
fn in_apps(hit: &Found, apps: &[String]) -> bool {
    let Some(app) = hit.app.as_ref().filter(|app| apps.contains(app)) else {
        return false;
    };
    hit.shows
        .as_deref()
        .unwrap_or(&hit.resource)
        .strip_prefix("tl:")
        .and_then(|id| id.split_once(':'))
        .is_none_or(|(owner, _)| owner == app)
}

/// One hit as a typed answer carries it: the path it reads at, what it is, what it is called,
/// the action it offers there with the arguments it takes and, where it says so, when it was
/// written. A hit named by the resource it shows ([`Found::shows`]) offers no action there: its
/// own opens a window at it.
fn hit_row(path: &str, kind: &str, hit: &Found) -> Value {
    let mut row = serde_json::Map::new();
    row.insert("path".into(), json!(path));
    row.insert("kind".into(), json!(kind));
    row.insert("label".into(), json!(hit.label.trim()));
    let action = hit.open.as_ref().filter(|_| hit.shows.is_none());
    row.insert("action".into(), json!(action));
    if action.is_some() && !hit.arguments.is_empty() {
        row.insert("args".into(), Value::Object(hit.arguments.clone()));
    }
    if let Some(when) = hit.when {
        row.insert("when".into(), json!(when));
    }
    Value::Object(row)
}

/// The path on this computer of a home folder's file, from the `file://` address the search
/// names it by: its escaped bytes read back.
fn home_path(uri: &str) -> String {
    let escaped = uri.strip_prefix("file://").unwrap_or(uri).as_bytes();
    let mut bytes = Vec::with_capacity(escaped.len());
    let mut at = 0;
    while let Some(&byte) = escaped.get(at) {
        let decoded = (byte == b'%')
            .then(|| escaped.get(at.saturating_add(1)..at.saturating_add(3)))
            .flatten()
            .and_then(|hex| std::str::from_utf8(hex).ok())
            .and_then(|hex| u8::from_str_radix(hex, 16).ok());
        bytes.push(decoded.unwrap_or(byte));
        at = at.saturating_add(if decoded.is_some() { 3 } else { 1 });
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

/// A hit that is a file, not a resource of an app: its line and its typed row. A file of the
/// workspace's folder is named by its path there, which a computer that logged in has below the
/// workspace's folder and a page shows in Files; a file of the person's home folder, as their
/// session found it within what this caller's grant reaches, by its path on this computer.
fn file_line(hit: &Found) -> Option<(String, Value)> {
    if hit.kind == FOUND_FILE {
        let path = hit.resource.trim_matches('/');
        return Some((
            format!("{path}  file in the workspace's folder"),
            json!({"path": path, "kind": "file", "label": path}),
        ));
    }
    let what = match hit.kind.as_str() {
        FOUND_HOME_FILE => "file",
        FOUND_HOME_FOLDER => "folder",
        _ => return None,
    };
    let path = home_path(&hit.resource);
    Some((
        format!("{path}  {what} in the home folder"),
        json!({"path": path, "kind": what, "label": hit.label}),
    ))
}

/// `found`, a search's row, as the walk names it: by the resource it shows, where it shows one
/// beside the one its action runs on (a page of Settings and the section of the settings it
/// shows).
fn searched(found: &Found) -> tilo_actions::tree::Searched {
    tilo_actions::tree::Searched {
        resource: found
            .shows
            .clone()
            .unwrap_or_else(|| found.resource.clone()),
        kind: found.kind.clone(),
        label: found.label.clone(),
        app: found.app.clone(),
    }
}

/// The arguments of `found`'s action, as a line writes them after it; empty when it takes none.
fn arguments_said(found: &Found) -> String {
    if found.arguments.is_empty() {
        String::new()
    } else {
        format!("  with {}", Value::Object(found.arguments.clone()))
    }
}

/// A row the device answers from what it holds now that no directory of an app holds (a page of
/// Settings that shows no section of the settings, a setting on one, an installed app), as the
/// line an agent reads, its path and its kind: the action that opens it, on the app whose own
/// resource it runs on (`tl:<app>`, `app.<id>`), as the person's choosing the row runs it. An
/// agent finds what a person finds. `None` for any other row: one of an app's records that no
/// listing holds is one the index still keeps after it went, which names nothing.
fn opened_by(found: &Found) -> Option<(String, String, String)> {
    if ![FOUND_SETTINGS, FOUND_APP].contains(&found.kind.as_str()) {
        return None;
    }
    let app = found
        .resource
        .strip_prefix("tl:")
        .filter(|app| !app.contains(':'))
        .or_else(|| {
            found
                .resource
                .strip_prefix(tilo_actions::remote::APPLICATION_RESOURCE_PREFIX)
        })?;
    let path = tilo_actions::tree::app_names(&[app.to_owned()]).join("");
    let action = found
        .open
        .as_deref()
        .unwrap_or(tilo_actions::remote::APPLICATION_OPEN_ACTION);
    let line = format!(
        "{path}#{action}  {}{}",
        found.label.trim(),
        arguments_said(found)
    );
    Some((line, path, found.kind.clone()))
}

/// What a search that found nothing answers: what was looked through and what never is, so
/// that silence about something search does not reach is not taken for an answer.
fn nothing_matches(query: &str) -> String {
    format!(
        "No matches to show for {} in this scope. Recent edits may take time to appear. \
         Search covers readable app content and workspace files. It excludes the web, mail still \
         on its server and conversations you take no part in. Use tilo_ls to browse the apps.",
        json!(query.trim())
    )
}

impl<H: ActionProvider + Send + Sync + 'static> McpServer<H> {
    /// What the workspace's search finds for `needle`, asked as whoever calls it: said plainly
    /// when this device keeps no search, never answered with a ranking of its own.
    async fn searched(&self, needle: &str, within: &Within) -> Result<Vec<Found>, Failure> {
        let request = request(&SearchAction::Find {
            needle: needle.to_owned(),
            within: (!within.is_everything()).then(|| within.clone()),
        });
        let expected = request.invocation;
        let found = match self.host.invoke(&self.caller, request).await {
            Some(Ok(receipt)) => {
                crate::confirm::check_receipt(expected, &receipt)?;
                found(receipt)
            }
            Some(Err(error)) => Err(error),
            None => return Err("the host's search stopped answering".into()),
        };
        match found {
            Ok(hits) => Ok(hits),
            Err(ActionCallError::UnknownAction) => Err(
                "this host keeps no search of its workspace: list an app's directory instead \
                 (tilo_ls names the apps)"
                    .into(),
            ),
            Err(error) => Err(error.into()),
        }
    }

    /// `path` as the address the tools list the resource at, when it is
    /// written as the reference a person types (`#12`), or ends in the number
    /// a listing shows an item by (`notes/Todo/1`, the `#1` a person reads):
    /// what the workspace's search finds for it, named by the path `tilo_ls`
    /// writes. Any other path is itself.
    pub(super) async fn expand_reference(&self, path: &str) -> Result<String, Failure> {
        let (reference, after, numbered) = match split_reference(path) {
            Some((reference, after)) => (reference.to_owned(), after.to_owned(), false),
            None => match path.trim().rsplit_once('/') {
                Some((_, last)) if last.chars().all(|character| character.is_ascii_digit()) => {
                    (format!("#{last}"), String::new(), true)
                }
                _ => return Ok(path.to_owned()),
            },
        };
        let found = self.searched(&reference, &Within::default()).await?;
        let (_, running) = self.tree.providers().await?;
        let mut reads = FoundPaths::default();
        for hit in &found {
            if hit.kind == FOUND_FILE {
                continue;
            }
            if let Some((path, _)) = self
                .tree
                .locate(hit.app.as_deref(), &searched(hit), &running, &mut reads)
                .await
            {
                return Ok(format!("{path}{after}"));
            }
        }
        // A number that names nothing is not an address of its own: the path
        // stands, and the read it is of says what it finds.
        if numbered {
            return Ok(path.to_owned());
        }
        Err(format!(
            "no resource of the workspace reads as {reference}; tilo_ls lists the apps and what \
             they hold, and tilo_find looks for a word in them"
        )
        .into())
    }

    /// What the workspace holds, by the host's own search: on a desktop the
    /// one search it runs, the palette's ranking and `place_found`'s, so a
    /// text an agent asks for answers what the person sees, in the person's
    /// order; on a host with no desktop its ranking of the records it holds.
    /// Each result is named by the path `tilo_ls` and `tilo_do` take, an
    /// action as `path#action(params)`, so the next call acts on what this
    /// one found. A query narrows itself to a conversation and a stretch of
    /// time ([`Self::narrowed`]).
    ///
    /// A host with no search of its own is told so: answering by its apps'
    /// own directories here would be a second ranking beside the host's.
    pub(super) async fn agent_find(
        &self,
        args: FindArgs,
        structured: bool,
    ) -> Result<Reply, Failure> {
        let (words, within) = self.narrowed(&args.query).await?;
        if words.is_empty() && within.is_everything() {
            return Err("query needs a word to look for".into());
        }
        let limit = args.limit.unwrap_or(FIND_HITS).clamp(1, 100);
        let wanted = match args
            .app
            .as_deref()
            .map(str::trim)
            .filter(|app| !app.is_empty())
        {
            Some(app) => Some(self.app_ids(app).await?),
            None => None,
        };
        let found = self.searched(&words, &within).await?;
        if found.is_empty() {
            let mut reply = Reply::ok(nothing_matches(&args.query));
            reply.structured = structured.then(|| json!({"query": args.query.trim(), "hits": []}));
            return Ok(reply);
        }
        // Each resource once, by its path: the search ranks a resource and
        // the actions on it apart, and an agent acts on the resource. Each
        // directory is read once for all of the results it names. A hit is
        // named as the listing names it, type and all: the same program form.
        let (_, running) = self.tree.providers().await?;
        // Only what a listing shows: a provider a listing does not browse names no app this
        // answer offers.
        let running: Vec<_> = running
            .into_iter()
            .filter(|(_, entry)| tilo_actions::tree::browsable(entry))
            .collect();
        let forms = self.program_forms().await.unwrap_or_default();
        // Every directory this find reads once, for all the hits that name it: a search answers
        // many rows from one app's directory, and reading it again for each of them is what an
        // agent's find spends its time on.
        let mut reads = FoundPaths::default();
        let mut lines: Vec<String> = Vec::new();
        let mut hits: Vec<Value> = Vec::new();
        for hit in &found {
            if wanted.as_ref().is_some_and(|wanted| !in_apps(hit, wanted)) {
                continue;
            }
            if let Some((line, row)) = file_line(hit) {
                if !lines.contains(&line) {
                    hits.push(row);
                    lines.push(line);
                }
                continue;
            }
            let named = match self.found_line(hit, &running, &forms, &mut reads).await {
                Some(named) => Some(named),
                None => opened_by(hit),
            };
            let Some((line, path, kind)) = named else {
                continue;
            };
            // What says when it was written is answered with it, as a query's `after:` and
            // `before:` read a moment.
            let line = match hit.when.and_then(Within::said_at) {
                Some(at) => format!("{line}  {at}"),
                None => line,
            };
            if !lines.contains(&line) {
                // One hit per resource, by the path it reads at: the search
                // ranks a resource and each action on it apart, and a caller
                // acts on the resource.
                if !hits.iter().any(|hit: &Value| hit["path"] == path) {
                    hits.push(hit_row(&path, forms.kind(&kind).unwrap_or(&kind), hit));
                }
                lines.push(line);
            }
        }
        let mut text = format_find_lines(lines, limit, &args.query);
        let file = FOUND_FILE;
        let top_hits: Vec<Value> = hits.into_iter().take(limit).collect();
        let names_files = top_hits
            .iter()
            .any(|hit| hit["kind"] == file || hit["kind"] == "folder");
        let (typed_previews, any_untrusted) = match args.read.filter(|n| *n > 0) {
            Some(read_n) => {
                self.append_find_previews(&top_hits, read_n, structured, &mut text)
                    .await
            }
            None => (Vec::new(), false),
        };
        Ok(finish_find_reply(
            text,
            args.query.trim(),
            &top_hits,
            &typed_previews,
            structured,
            names_files || any_untrusted,
        ))
    }

    async fn append_find_previews(
        &self,
        top_hits: &[Value],
        read_n: usize,
        structured: bool,
        text: &mut String,
    ) -> (Vec<Value>, bool) {
        let to_read = read_n.min(FIND_READ_MAX);
        let mut read_paths: Vec<String> = Vec::new();
        for path in top_hits
            .iter()
            .filter(|h| h["kind"] != FOUND_FILE && h["kind"] != "folder")
            .filter_map(|h| h["path"].as_str())
        {
            if !read_paths.iter().any(|seen| seen == path) {
                read_paths.push(path.to_owned());
                if read_paths.len() >= to_read {
                    break;
                }
            }
        }
        if read_paths.is_empty() {
            return (Vec::new(), false);
        }
        let per_hit = READ_CHARS
            .checked_div(read_paths.len())
            .unwrap_or(READ_CHARS)
            .clamp(1_000, 3_000);
        let reads = join_all(
            read_paths
                .iter()
                .map(|p| Box::pin(self.agent_read_one_raw(p, None, Some(per_hit), false)))
                .collect(),
        )
        .await;
        let mut preview_text = String::new();
        let mut typed_previews: Vec<Value> = Vec::new();
        let mut any_untrusted = false;
        for (path, res) in read_paths.into_iter().zip(reads) {
            if let Ok((r, outside)) = res
                && !r.failed
                && !r.text.trim().is_empty()
            {
                any_untrusted |= outside;
                let _ = write!(preview_text, "\n\n== {path} ==\n{}", r.text);
                if structured {
                    typed_previews.push(json!({"path": path, "text": r.text}));
                }
            }
        }
        if !preview_text.is_empty() {
            text.push_str("\n\n--- Top matches ---");
            text.push_str(&preview_text);
        }
        (typed_previews, any_untrusted)
    }

    /// The words of `query`, and what the rest of it narrows the search to: `in:here` (the
    /// conversation this turn is in) or `in:` a conversation's path as `tilo_ls` lists it,
    /// `after:` and `before:` a day (`2026-11-10`) or a moment (`2026-11-10T14:00:00Z`).
    async fn narrowed(&self, query: &str) -> Result<(String, Within), String> {
        let moment = |name: &str, text: &str| {
            Within::moment(text).ok_or_else(|| {
                format!(
                    "{name}: takes a day (2026-11-10) or a moment (2026-11-10T14:00:00Z), not \
                     {text:?}"
                )
            })
        };
        let mut within = Within::default();
        let mut words: Vec<&str> = Vec::new();
        for word in query.split_whitespace() {
            if let Some(place) = word.strip_prefix("in:") {
                within.place = Some(self.placed(place).await?);
            } else if let Some(text) = word.strip_prefix("after:") {
                within.after = Some(moment("after", text)?);
            } else if let Some(text) = word.strip_prefix("before:") {
                within.before = Some(moment("before", text)?);
            } else {
                words.push(word);
            }
        }
        Ok((words.join(" "), within))
    }

    /// What `in:` names: `here`, the conversation this turn is in, or a conversation by the
    /// path `tilo_ls` lists it at.
    async fn placed(&self, place: &str) -> Result<String, String> {
        if place == "here" {
            return self
                .caller
                .turn()
                .map(|turn| turn.conversation.clone())
                .ok_or_else(|| {
                    "in:here is the conversation a turn is in, and this session is in none: \
                     name one by its path (in:chat/…)"
                        .to_owned()
                });
        }
        let parsed = Address::parse(place)?;
        match self.resolve(&parsed).await?.0 {
            Ok(Resolved {
                node: Some(node), ..
            }) => Ok(node.id),
            Ok(_) => Err(format!("in:{place} names an app, not a conversation in it")),
            Err(note) => Err(note),
        }
    }

    /// The app ids `name` means, among the apps this workspace runs and
    /// installs: its whole id or the name `tilo_ls` lists it by, any case. An
    /// error names the apps there are when it names none, so a search
    /// narrowed to an app that is not there does not answer that nothing
    /// matches.
    pub(super) async fn app_ids(&self, name: &str) -> Result<Vec<String>, String> {
        let (_, running) = self.tree.providers().await?;
        let seen: Vec<String> = running
            .iter()
            .filter(|(_, entry)| tilo_actions::tree::browsable(entry))
            .filter_map(|(_, app)| app["app_id"].as_str().map(str::to_owned))
            .collect();
        let installed = self.tree.installed().await;
        let unread = installed.as_ref().err().map(ToString::to_string);
        tilo_actions::tree::apps_named(
            name,
            &seen,
            &installed.unwrap_or_default(),
            unread.as_deref(),
        )
    }

    /// One result as the line an agent reads: the path `tilo_ls` names the
    /// resource by, then what it is, or the action it offers after `#`, and
    /// the path and kind it stands at. `forms` names the type as the listing
    /// does (`tasks.Task`), so a row here reads back the same as a row there.
    pub(super) async fn found_line(
        &self,
        found: &Found,
        running: &[(String, Value)],
        forms: &ProgramForms,
        reads: &mut FoundPaths,
    ) -> Option<(String, String, String)> {
        let located = self
            .tree
            .locate(found.app.as_deref(), &searched(found), running, reads)
            .await;
        // The path is `locate`'s, which is the one `tilo_ls` lists the
        // resource at: a search row and a listing name it the same way. One
        // no listing holds is answered by its action where the device answers
        // it live ([`opened_by`]), and left out otherwise.
        let (named, written) = located?;
        let kind = forms.kind(&written).unwrap_or(&written);
        let label = found.label.trim();
        // A row named by the resource it shows is that resource: its own
        // action opens a window at it, which the path does not run.
        let action = found.open.as_deref().filter(|_| found.shows.is_none());
        let line = match action {
            // The resource's own `open` names the resource itself, with what
            // it is called when the path does not say it (a note named by its
            // id, a file whose name holds a slash); any other action is
            // written after `#`, with the arguments it takes.
            Some("open") | None => {
                let said = named.rsplit('/').next() == Some(label) || label.is_empty();
                if said {
                    format!("{named}  {kind}")
                } else {
                    format!("{named}  {kind}  {label}")
                }
            }
            Some(action) => format!("{named}#{action}  {label}{}", arguments_said(found)),
        };
        Some((line, named, written))
    }
}

fn format_find_lines(lines: Vec<String>, limit: usize, query: &str) -> String {
    let total = lines.len();
    let mut text = String::new();
    for line in lines.into_iter().take(limit) {
        if !text.is_empty() {
            text.push('\n');
        }
        text.push_str(&line);
    }
    if total > limit {
        let _ = write!(
            text,
            "\n… {} more; narrow the query or raise limit",
            total.saturating_sub(limit)
        );
    }
    if text.is_empty() {
        nothing_matches(query)
    } else {
        text
    }
}

fn finish_find_reply(
    text: String,
    query: &str,
    top_hits: &[Value],
    typed_previews: &[Value],
    structured: bool,
    labelled: bool,
) -> Reply {
    let mut reply = Reply::ok(text);
    if structured {
        let mut body = json!({
            "query": query,
            "hits": top_hits,
        });
        if !typed_previews.is_empty()
            && let Some(fields) = body.as_object_mut()
        {
            fields.insert("previews".into(), json!(typed_previews));
        }
        reply.structured = Some(body);
    }
    if labelled { reply.labelled() } else { reply }
}

#[cfg(test)]
#[path = "search_receipts.rs"]
mod search_receipts;
