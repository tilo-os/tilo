//! Dirty-file-only atomic Markdown folder mirror and `sync-disk` human-edit reconciler under
//! `person_settings_root(person)/knowledge/<workspace>/`.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::time::Instant;

use tilo_actions::remote::person_knowledge::{
    ClaimRecord, ConceptRecord, EntityKind, EntityRecord, KnowledgeAuthority, KnowledgeEventRecord,
    KnowledgeSphere, SyncDiskResult,
};

use super::index::KnowledgeIndex;
use super::model::{
    DirtySet, KnowledgeBook, clean_one_line, clean_text, concept_rel_path, entity_rel_path,
    event_rel_path, fold_key, slugify,
};

const MAX_MD_READ_BYTES: u64 = 256 * 1024;

fn write_atomic_md(root: &Path, rel: &str, body: &str) -> Result<(), String> {
    if rel.contains("..") || rel.starts_with('/') {
        return Err(format!("Unsafe relative markdown path '{rel}'."));
    }
    let full = root.join(rel);
    tilo_files::native::atomic::write_private(&full, body.as_bytes()).map_err(|e| e.to_string())
}

fn yaml_escape(raw: &str) -> String {
    let clean = clean_one_line(raw, 400);
    let escaped = clean.replace('\\', "\\\\").replace('"', "\\\"");
    format!("\"{escaped}\"")
}

fn yaml_list(items: &[String]) -> String {
    if items.is_empty() {
        return "[]".to_owned();
    }
    let inner: Vec<String> = items.iter().map(|s| yaml_escape(s)).collect();
    format!("[{}]", inner.join(", "))
}

#[must_use]
pub fn render_concept_md(c: &ConceptRecord) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "---");
    let _ = writeln!(out, "id: {}", yaml_escape(&c.id));
    let _ = writeln!(out, "slug: {}", yaml_escape(&c.slug));
    let _ = writeln!(out, "prefLabel: {}", yaml_escape(&c.pref_label));
    let _ = writeln!(out, "altLabels: {}", yaml_list(&c.alt_labels));
    let _ = writeln!(out, "sphere: {}", yaml_escape(c.sphere.as_str()));
    let _ = writeln!(out, "authority: {}", yaml_escape(c.authority.as_str()));
    let _ = writeln!(out, "sourceRef: {}", yaml_escape(&c.source_ref));
    let _ = writeln!(out, "updatedAtMs: {}", c.updated_at_ms);
    let _ = writeln!(out, "---\n");
    let _ = writeln!(out, "# {}\n", c.pref_label);
    let _ = writeln!(out, "## Definition\n{}\n", c.definition);
    if !c.scope_note.is_empty() {
        let _ = writeln!(out, "## Scope Note\n{}\n", c.scope_note);
    }
    if !c.broader.is_empty() || !c.narrower.is_empty() || !c.related.is_empty() {
        out.push_str("## Relations\n");
        if !c.broader.is_empty() {
            let _ = writeln!(out, "- Broader: {}", c.broader.join(", "));
        }
        if !c.narrower.is_empty() {
            let _ = writeln!(out, "- Narrower: {}", c.narrower.join(", "));
        }
        if !c.related.is_empty() {
            let _ = writeln!(out, "- Related: {}", c.related.join(", "));
        }
        out.push('\n');
    }
    let _ = writeln!(out, "## Provenance");
    let _ = writeln!(out, "- Source: `{}`", c.source_ref);
    let _ = writeln!(
        out,
        "- Authority: `{}` (by `{}`)",
        c.authority.as_str(),
        c.by
    );
    if !c.excerpt.is_empty() {
        let _ = writeln!(out, "- Excerpt: {}", c.excerpt);
    }
    out
}

#[must_use]
#[allow(
    clippy::too_many_lines,
    reason = "renders full entity frontmatter, active claims, contradictions, and superseded history"
)]
pub fn render_entity_md(book: &KnowledgeBook, index: &KnowledgeIndex, e: &EntityRecord) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "---");
    let _ = writeln!(out, "id: {}", yaml_escape(&e.id));
    let _ = writeln!(out, "slug: {}", yaml_escape(&e.slug));
    let _ = writeln!(out, "kind: {}", yaml_escape(e.kind.as_str()));
    let _ = writeln!(out, "sphere: {}", yaml_escape(e.sphere.as_str()));
    let _ = writeln!(out, "canonicalName: {}", yaml_escape(&e.canonical_name));
    let _ = writeln!(out, "aliases: {}", yaml_list(&e.aliases));
    let _ = writeln!(out, "status: {}", yaml_escape(&e.status));
    let _ = writeln!(out, "authority: {}", yaml_escape(e.authority.as_str()));
    let _ = writeln!(out, "sourceRef: {}", yaml_escape(&e.source_ref));
    let _ = writeln!(out, "updatedAtMs: {}", e.updated_at_ms);
    let _ = writeln!(out, "---\n");
    let _ = writeln!(out, "# {}\n", e.canonical_name);
    let _ = writeln!(out, "## Summary\n{}\n", e.summary);

    if !e.attributes.is_empty() {
        out.push_str("## Attributes\n");
        for (k, v) in &e.attributes {
            let _ = writeln!(out, "- **{k}**: {v}");
        }
        out.push('\n');
    }

    let mut active_obs: Vec<&ClaimRecord> = Vec::new();
    let mut active_sub: Vec<&ClaimRecord> = Vec::new();
    let mut history: Vec<&ClaimRecord> = Vec::new();
    for cid in index.all_subject_claims(&e.id) {
        if let Some(cl) = book.claims.get(cid) {
            if cl.superseded_at_ms.is_some() {
                history.push(cl);
            } else if cl.epistemic == tilo_actions::remote::person_knowledge::EpistemicKind::Subtext
            {
                active_sub.push(cl);
            } else {
                active_obs.push(cl);
            }
        }
    }
    active_obs.sort_by_key(|c| std::cmp::Reverse(c.recorded_at_ms));
    active_sub.sort_by_key(|c| std::cmp::Reverse(c.recorded_at_ms));
    history.sort_by_key(|c| std::cmp::Reverse(c.recorded_at_ms));

    out.push_str("## Active Claims\n");
    if active_obs.is_empty() {
        out.push_str("_None recorded yet._\n\n");
    } else {
        for cl in active_obs {
            let val =
                book.describe_claim_object(cl.object_entity_id.as_deref(), &cl.object_literal);
            let _ = writeln!(
                out,
                "- `{}` (slot `{}`): {} — [{} · {} · valid from {} | ref: `{}` | id: `{}`]",
                cl.predicate.as_str(),
                cl.slot_key,
                val,
                cl.confidence.as_str(),
                cl.authority.as_str(),
                cl.valid_from,
                cl.source_ref,
                cl.id
            );
        }
        out.push('\n');
    }

    let ctrs: Vec<_> = book
        .contradictions
        .values()
        .filter(|c| !c.resolved && c.subject_id == e.id)
        .collect();
    if !active_sub.is_empty() || !ctrs.is_empty() {
        out.push_str("## Subtext & Tensions\n");
        for cl in active_sub {
            let val =
                book.describe_claim_object(cl.object_entity_id.as_deref(), &cl.object_literal);
            let _ = writeln!(
                out,
                "- [subtext `{}`] {} [{} | ref: `{}`]",
                cl.predicate.as_str(),
                val,
                cl.confidence.as_str(),
                cl.source_ref
            );
        }
        for ctr in ctrs {
            let _ = writeln!(
                out,
                "- [{}] {} — {} (id: `{}`)",
                ctr.kind.as_str(),
                ctr.headline,
                ctr.detail,
                ctr.id
            );
        }
        out.push('\n');
    }

    let incoming: Vec<&ClaimRecord> = index
        .incoming_active_claims(&e.id)
        .iter()
        .filter_map(|cid| book.claims.get(cid))
        .filter(|c| c.superseded_at_ms.is_none())
        .collect();
    if !incoming.is_empty() {
        out.push_str("## Incoming Connections\n");
        for cl in incoming {
            let _ = writeln!(
                out,
                "- **{}** `{}` → {} [ref: `{}`]",
                book.entity_name(&cl.subject_id),
                cl.predicate.as_str(),
                e.canonical_name,
                cl.source_ref
            );
        }
        out.push('\n');
    }

    if !history.is_empty() {
        out.push_str("## Superseded History\n");
        for cl in history.iter().take(24) {
            let val =
                book.describe_claim_object(cl.object_entity_id.as_deref(), &cl.object_literal);
            let _ = writeln!(
                out,
                "- `{}` (slot `{}`): {} [{}..{} | superseded by `{}` | ref: `{}`]",
                cl.predicate.as_str(),
                cl.slot_key,
                val,
                cl.valid_from,
                cl.valid_to,
                cl.superseded_by.as_deref().unwrap_or("none"),
                cl.source_ref
            );
        }
        out.push('\n');
    }
    out
}

#[must_use]
pub fn render_event_md(ev: &KnowledgeEventRecord) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "---");
    let _ = writeln!(out, "id: {}", yaml_escape(&ev.id));
    let _ = writeln!(out, "kind: {}", yaml_escape(ev.kind.as_str()));
    let _ = writeln!(out, "date: {}", yaml_escape(&ev.at_date));
    let _ = writeln!(out, "sourceRef: {}", yaml_escape(&ev.source_ref));
    let _ = writeln!(out, "by: {}", yaml_escape(&ev.by));
    let _ = writeln!(out, "---\n");
    let _ = writeln!(out, "# [{}] {}\n", ev.at_date, ev.title);
    if !ev.summary.is_empty() {
        let _ = writeln!(out, "{}\n", ev.summary);
    }
    let _ = writeln!(
        out,
        "- Concepts touched: {}\n- Entities touched: {}\n- Claims added: {}\n- Claims superseded: {}\n- Contradictions flagged: {}",
        ev.concepts_touched,
        ev.entities_touched,
        ev.claims_added,
        ev.claims_superseded,
        ev.contradictions_flagged
    );
    out
}

#[must_use]
pub fn render_contradictions_md(book: &KnowledgeBook) -> String {
    let mut out = String::from("# Contradictions, Tensions & Authority Conflicts\n\n");
    let mut open: Vec<_> = book
        .contradictions
        .values()
        .filter(|c| !c.resolved)
        .collect();
    open.sort_by_key(|c| std::cmp::Reverse(c.detected_at_ms));
    out.push_str("## Open\n");
    if open.is_empty() {
        out.push_str("_No open contradictions._\n\n");
    } else {
        for c in open {
            let subj = if c.subject_id.is_empty() {
                "Glossary".to_owned()
            } else {
                book.entity_name(&c.subject_id)
            };
            let _ = writeln!(
                out,
                "- **[{}]** ({subj}) {} — {} [refs: {} | id: `{}`]",
                c.kind.as_str(),
                c.headline,
                c.detail,
                c.source_refs.join(", "),
                c.id
            );
        }
        out.push('\n');
    }
    let mut closed: Vec<_> = book
        .contradictions
        .values()
        .filter(|c| c.resolved)
        .collect();
    closed.sort_by_key(|c| std::cmp::Reverse(c.resolved_at_ms.unwrap_or(c.detected_at_ms)));
    if !closed.is_empty() {
        out.push_str("## Resolved\n");
        for c in closed.into_iter().take(40) {
            let _ = writeln!(
                out,
                "- ~~[{}] {}~~ — Resolved by `{}`: {} (id: `{}`)",
                c.kind.as_str(),
                c.headline,
                c.resolved_by,
                c.resolution,
                c.id
            );
        }
    }
    out
}

#[must_use]
pub fn render_index_md(book: &KnowledgeBook) -> String {
    let active_claims = book
        .claims
        .values()
        .filter(|c| c.superseded_at_ms.is_none())
        .count();
    let open_ctrs = book.contradictions.values().filter(|c| !c.resolved).count();
    let mut out = String::from("# Knowledge Graph Index\n\n");
    let _ = writeln!(
        out,
        "- Concepts: {} | Entities: {} | Active claims: {} | Open tensions/contradictions: {} | Events: {}\n",
        book.concepts.len(),
        book.entities.len(),
        active_claims,
        open_ctrs,
        book.events.len()
    );
    if open_ctrs > 0 {
        let _ = writeln!(
            out,
            "- See [contradictions.md](contradictions.md) ({open_ctrs} open)\n"
        );
    }
    if !book.concepts.is_empty() {
        out.push_str("## Glossary\n");
        let mut concepts: Vec<_> = book.concepts.values().collect();
        concepts.sort_by(|a, b| a.pref_label.cmp(&b.pref_label));
        for c in concepts {
            let _ = writeln!(
                out,
                "- [{}]({}) [{} · {}]",
                c.pref_label,
                concept_rel_path(c),
                c.sphere.as_str(),
                c.authority.as_str()
            );
        }
        out.push('\n');
    }
    if !book.entities.is_empty() {
        out.push_str("## Mastered Entities\n");
        let mut by_group: BTreeMap<(String, String), Vec<&EntityRecord>> = BTreeMap::new();
        for e in book.entities.values() {
            by_group
                .entry((e.sphere.as_str().to_owned(), e.kind.as_str().to_owned()))
                .or_default()
                .push(e);
        }
        for ((sphere, kind), mut list) in by_group {
            list.sort_by(|a, b| a.canonical_name.cmp(&b.canonical_name));
            let _ = writeln!(out, "### {sphere} / {kind}");
            for e in list {
                let st = if e.status.is_empty() {
                    String::new()
                } else {
                    format!(" ({})", e.status)
                };
                let _ = writeln!(
                    out,
                    "- [{}]({}){st} [{}]",
                    e.canonical_name,
                    entity_rel_path(e),
                    e.authority.as_str()
                );
            }
            out.push('\n');
        }
    }
    if !book.events.is_empty() {
        out.push_str("## Recent Update Events\n");
        for ev in book.events.iter().rev().take(20) {
            let _ = writeln!(
                out,
                "- [{}] [{}]({}) ({} claims added, {} superseded)",
                ev.at_date,
                ev.title,
                event_rel_path(ev),
                ev.claims_added,
                ev.claims_superseded
            );
        }
    }
    out
}

/// Dirty-file-only atomic flush to disk: rewrites ONLY modified concepts/entities, new events,
/// contradictions (when changed), and `INDEX.md`, and removes deleted paths from `merge-entities`.
pub fn flush_dirty(
    root: &Path,
    book: &KnowledgeBook,
    index: &KnowledgeIndex,
    dirty: &DirtySet,
) -> Result<Vec<String>, String> {
    if dirty.is_empty() {
        return Ok(Vec::new());
    }
    let mut written = Vec::new();
    for rel in &dirty.removed_files {
        if !rel.contains("..") && !rel.starts_with('/') {
            let p = root.join(rel);
            if let Err(err) = std::fs::remove_file(&p)
                && err.kind() != std::io::ErrorKind::NotFound
            {
                return Err(err.to_string());
            }
        }
    }
    for cid in &dirty.concepts {
        if let Some(c) = book.concepts.get(cid) {
            let rel = concept_rel_path(c);
            write_atomic_md(root, &rel, &render_concept_md(c))?;
            written.push(rel);
        }
    }
    for eid in &dirty.entities {
        if let Some(e) = book.entities.get(eid) {
            let rel = entity_rel_path(e);
            write_atomic_md(root, &rel, &render_entity_md(book, index, e))?;
            written.push(rel);
        }
    }
    for ev in &dirty.events {
        let rel = event_rel_path(ev);
        write_atomic_md(root, &rel, &render_event_md(ev))?;
        written.push(rel);
    }
    if dirty.write_contradictions {
        write_atomic_md(root, "contradictions.md", &render_contradictions_md(book))?;
        written.push("contradictions.md".to_owned());
    }
    if dirty.write_index || !written.is_empty() || !dirty.removed_files.is_empty() {
        write_atomic_md(root, "INDEX.md", &render_index_md(book))?;
        written.push("INDEX.md".to_owned());
    }
    Ok(written)
}

pub fn write_all_markdown(
    root: &Path,
    book: &KnowledgeBook,
    index: &KnowledgeIndex,
) -> Result<Vec<String>, String> {
    let mut dirty = DirtySet {
        concepts: book.concepts.keys().cloned().collect(),
        entities: book.entities.keys().cloned().collect(),
        removed_files: Vec::new(),
        events: book.events.iter().rev().take(30).cloned().collect(),
        write_contradictions: true,
        write_index: true,
    };
    if dirty.concepts.is_empty() && dirty.entities.is_empty() {
        dirty.write_index = true;
    }
    flush_dirty(root, book, index, &dirty)
}

#[derive(Default)]
struct ParsedMd {
    frontmatter: BTreeMap<String, String>,
    lists: BTreeMap<String, Vec<String>>,
    sections: BTreeMap<String, String>,
}

fn unquote(raw: &str) -> String {
    let s = raw.trim();
    if s.len() >= 2
        && ((s.starts_with('"') && s.ends_with('"')) || (s.starts_with('\'') && s.ends_with('\'')))
    {
        let inner = s.get(1..s.len().saturating_sub(1)).unwrap_or("");
        inner.replace("\\\"", "\"").replace("\\\\", "\\")
    } else {
        s.to_owned()
    }
}

fn parse_inline_yaml_list(raw: &str) -> Vec<String> {
    let trimmed = raw.trim();
    let Some(inner) = trimmed.strip_prefix('[').and_then(|s| s.strip_suffix(']')) else {
        return Vec::new();
    };
    let mut items = Vec::new();
    let mut buf = String::new();
    let mut in_quotes = false;
    let mut escape = false;
    for ch in inner.chars() {
        if escape {
            buf.push(ch);
            escape = false;
            continue;
        }
        if ch == '\\' && in_quotes {
            escape = true;
            continue;
        }
        if ch == '"' {
            in_quotes = !in_quotes;
            buf.push(ch);
            continue;
        }
        if ch == ',' && !in_quotes {
            let item = unquote(&buf);
            if !item.is_empty() {
                items.push(item);
            }
            buf.clear();
        } else {
            buf.push(ch);
        }
    }
    let last = unquote(&buf);
    if !last.is_empty() {
        items.push(last);
    }
    items
}

fn parse_markdown_doc(content: &str) -> ParsedMd {
    let mut parsed = ParsedMd::default();
    let mut lines = content.lines().peekable();
    if lines.peek().is_some_and(|l| l.trim() == "---") {
        let _ = lines.next();
        let mut active_list_key: Option<String> = None;
        for line in lines.by_ref() {
            if line.trim() == "---" {
                break;
            }
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            if let Some(item) = trimmed.strip_prefix("- ") {
                if let Some(ref key) = active_list_key {
                    let val = unquote(item);
                    if !val.is_empty() {
                        parsed.lists.entry(key.clone()).or_default().push(val);
                    }
                }
                continue;
            }
            if let Some((k, v)) = trimmed.split_once(':') {
                let key = k.trim().to_owned();
                let val = v.trim();
                if val.starts_with('[') && val.ends_with(']') {
                    parsed
                        .lists
                        .insert(key.clone(), parse_inline_yaml_list(val));
                    active_list_key = None;
                } else if val.is_empty() {
                    active_list_key = Some(key);
                } else {
                    parsed.frontmatter.insert(key, unquote(val));
                    active_list_key = None;
                }
            }
        }
    }

    let mut current_sec: Option<String> = None;
    let mut sec_buf = String::new();
    let flush = |sec: &mut Option<String>, buf: &mut String, out: &mut BTreeMap<String, String>| {
        if let Some(name) = sec.take() {
            out.insert(name, buf.trim().to_owned());
        }
        buf.clear();
    };
    for line in lines {
        if let Some(heading) = line.strip_prefix("## ") {
            flush(&mut current_sec, &mut sec_buf, &mut parsed.sections);
            current_sec = Some(heading.trim().to_ascii_lowercase());
        } else if current_sec.is_some() {
            if !sec_buf.is_empty() {
                sec_buf.push('\n');
            }
            sec_buf.push_str(line);
        }
    }
    flush(&mut current_sec, &mut sec_buf, &mut parsed.sections);
    parsed
}

fn collect_md_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in rd.flatten() {
        let p = entry.path();
        if p.is_dir() {
            collect_md_files(&p, out);
        } else if p.extension().and_then(|e| e.to_str()) == Some("md") {
            out.push(p);
        }
    }
}

/// Scans `glossary/` and `entities/` Markdown files, detects human hand-edits, and reconciles
/// them into `KnowledgeBook` at `KnowledgeAuthority::Person`.
#[allow(
    clippy::too_many_lines,
    reason = "scans glossary and entity markdown trees and reconciles human edits at Person authority"
)]
pub fn sync_from_disk(
    root: &Path,
    book: &mut KnowledgeBook,
    index: &mut KnowledgeIndex,
    rebuild_markdown: bool,
    now_ms: i64,
) -> Result<SyncDiskResult, String> {
    let start = Instant::now();
    let mut dirty = DirtySet::default();
    let mut files_scanned = 0_u32;
    let mut concepts_promoted = 0_u32;
    let mut entities_promoted = 0_u32;

    let mut glossary_files = Vec::new();
    collect_md_files(&root.join("glossary"), &mut glossary_files);
    for path in glossary_files {
        let Ok(meta) = std::fs::metadata(&path) else {
            continue;
        };
        if meta.len() > MAX_MD_READ_BYTES {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        files_scanned = files_scanned.saturating_add(1);
        let parsed = parse_markdown_doc(&text);
        let id_hint = parsed.frontmatter.get("id").map_or("", String::as_str);
        let label = parsed
            .frontmatter
            .get("prefLabel")
            .cloned()
            .unwrap_or_else(|| {
                path.file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .replace('-', " ")
            });
        let def = parsed
            .sections
            .get("definition")
            .map(|s| clean_text(s, 2_000))
            .unwrap_or_default();
        let scope = parsed
            .sections
            .get("scope note")
            .map(|s| clean_text(s, 1_200))
            .unwrap_or_default();
        let alts = parsed.lists.get("altLabels").cloned().unwrap_or_default();
        let sphere = parsed
            .frontmatter
            .get("sphere")
            .and_then(|s| KnowledgeSphere::parse(s))
            .unwrap_or(KnowledgeSphere::General);

        if let Some(cid) = book
            .resolve_concept_id(id_hint)
            .or_else(|| book.resolve_concept_id(&label))
            && let Some(existing) = book.concepts.get_mut(&cid)
        {
            let def_changed = !def.is_empty() && fold_key(&existing.definition) != fold_key(&def);
            let scope_changed =
                !scope.is_empty() && fold_key(&existing.scope_note) != fold_key(&scope);
            let label_changed =
                !label.trim().is_empty() && fold_key(&existing.pref_label) != fold_key(&label);
            let alts_changed = !alts.is_empty()
                && alts.iter().any(|a| {
                    !existing
                        .alt_labels
                        .iter()
                        .any(|e| fold_key(e) == fold_key(a))
                });
            if def_changed || scope_changed || label_changed || alts_changed {
                if def_changed {
                    existing.definition = def;
                }
                if scope_changed {
                    existing.scope_note = scope;
                }
                if label_changed {
                    existing.pref_label = clean_one_line(&label, 120);
                }
                if alts_changed {
                    for a in alts {
                        let ca = clean_one_line(&a, 120);
                        if !ca.is_empty()
                            && !existing
                                .alt_labels
                                .iter()
                                .any(|e| fold_key(e) == fold_key(&ca))
                        {
                            existing.alt_labels.push(ca);
                        }
                    }
                }
                existing.authority = KnowledgeAuthority::Person;
                "person-disk-sync".clone_into(&mut existing.by);
                existing.updated_at_ms = now_ms;
                let snap = existing.clone();
                index.reindex_concept(&snap);
                dirty.concepts.insert(cid);
                dirty.write_index = true;
                concepts_promoted = concepts_promoted.saturating_add(1);
            }
        } else if !label.trim().is_empty() && !def.is_empty() {
            let slug = slugify(&label);
            let id = format!(
                "con-{}",
                blake3::hash(format!("disk|{slug}|{now_ms}").as_bytes())
                    .to_hex()
                    .as_str()
                    .get(..10)
                    .unwrap_or("0000000000")
            );
            let rec = ConceptRecord {
                id: id.clone(),
                slug,
                pref_label: clean_one_line(&label, 120),
                alt_labels: alts,
                definition: def,
                scope_note: scope,
                sphere,
                broader: Vec::new(),
                narrower: Vec::new(),
                related: Vec::new(),
                source_ref: parsed
                    .frontmatter
                    .get("sourceRef")
                    .cloned()
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| "disk:glossary".to_owned()),
                excerpt: String::new(),
                authority: KnowledgeAuthority::Person,
                by: "person-disk-sync".to_owned(),
                created_at_ms: now_ms,
                updated_at_ms: now_ms,
            };
            book.concepts.insert(id.clone(), rec.clone());
            index.reindex_concept(&rec);
            dirty.concepts.insert(id);
            dirty.write_index = true;
            concepts_promoted = concepts_promoted.saturating_add(1);
        }
    }

    let mut entity_files = Vec::new();
    collect_md_files(&root.join("entities"), &mut entity_files);
    for path in entity_files {
        let Ok(meta) = std::fs::metadata(&path) else {
            continue;
        };
        if meta.len() > MAX_MD_READ_BYTES {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        files_scanned = files_scanned.saturating_add(1);
        let parsed = parse_markdown_doc(&text);
        let id_hint = parsed.frontmatter.get("id").map_or("", String::as_str);
        let name = parsed
            .frontmatter
            .get("canonicalName")
            .cloned()
            .unwrap_or_else(|| {
                path.file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .replace('-', " ")
            });
        let summary = parsed
            .sections
            .get("summary")
            .map(|s| clean_text(s, 1_500))
            .unwrap_or_default();
        let status = parsed
            .frontmatter
            .get("status")
            .map(|s| clean_one_line(s, 80))
            .unwrap_or_default();
        let aliases = parsed.lists.get("aliases").cloned().unwrap_or_default();
        let sphere = parsed
            .frontmatter
            .get("sphere")
            .and_then(|s| KnowledgeSphere::parse(s))
            .unwrap_or(KnowledgeSphere::General);
        let kind = parsed
            .frontmatter
            .get("kind")
            .and_then(|s| EntityKind::parse(s))
            .unwrap_or(EntityKind::Topic);

        if let Some(eid) = book
            .resolve_entity_id(id_hint)
            .or_else(|| book.resolve_entity_id(&name))
            && let Some(existing) = book.entities.get_mut(&eid)
        {
            let sum_changed =
                !summary.is_empty() && fold_key(&existing.summary) != fold_key(&summary);
            let st_changed = !status.is_empty() && fold_key(&existing.status) != fold_key(&status);
            let name_changed =
                !name.trim().is_empty() && fold_key(&existing.canonical_name) != fold_key(&name);
            let aliases_changed = !aliases.is_empty()
                && aliases
                    .iter()
                    .any(|a| !existing.aliases.iter().any(|e| fold_key(e) == fold_key(a)));
            if sum_changed || st_changed || name_changed || aliases_changed {
                if sum_changed {
                    existing.summary = summary;
                }
                if st_changed {
                    existing.status = status;
                }
                if name_changed {
                    existing.canonical_name = clean_one_line(&name, 140);
                }
                if aliases_changed {
                    for a in aliases {
                        let ca = clean_one_line(&a, 120);
                        if !ca.is_empty()
                            && !existing
                                .aliases
                                .iter()
                                .any(|e| fold_key(e) == fold_key(&ca))
                        {
                            existing.aliases.push(ca);
                        }
                    }
                }
                existing.authority = KnowledgeAuthority::Person;
                "person-disk-sync".clone_into(&mut existing.by);
                existing.updated_at_ms = now_ms;
                let snap = existing.clone();
                index.reindex_entity(book, &snap);
                dirty.entities.insert(eid);
                dirty.write_index = true;
                entities_promoted = entities_promoted.saturating_add(1);
            }
        } else if !name.trim().is_empty() {
            let slug = slugify(&name);
            let id = format!(
                "ent-{}",
                blake3::hash(format!("disk|{}|{slug}|{now_ms}", kind.as_str()).as_bytes())
                    .to_hex()
                    .as_str()
                    .get(..10)
                    .unwrap_or("0000000000")
            );
            let rec = EntityRecord {
                id: id.clone(),
                slug,
                kind,
                sphere,
                canonical_name: clean_one_line(&name, 140),
                aliases,
                summary,
                status,
                attributes: BTreeMap::new(),
                source_ref: parsed
                    .frontmatter
                    .get("sourceRef")
                    .cloned()
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| "disk:entity".to_owned()),
                authority: KnowledgeAuthority::Person,
                by: "person-disk-sync".to_owned(),
                created_at_ms: now_ms,
                updated_at_ms: now_ms,
            };
            book.entities.insert(id.clone(), rec.clone());
            index.reindex_entity(book, &rec);
            dirty.entities.insert(id);
            dirty.write_index = true;
            entities_promoted = entities_promoted.saturating_add(1);
        }
    }

    if concepts_promoted > 0 || entities_promoted > 0 {
        book.updated_at_ms = now_ms;
    }

    let dirty_files = if rebuild_markdown {
        write_all_markdown(root, book, index)?
    } else {
        flush_dirty(root, book, index, &dirty)?
    };

    Ok(SyncDiskResult {
        concepts_promoted,
        entities_promoted,
        files_scanned,
        dirty_files,
        elapsed_us: u64::try_from(start.elapsed().as_micros()).unwrap_or(u64::MAX),
    })
}
