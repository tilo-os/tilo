//! Send only the changed passage through the signed paragraph action.

use super::{Json, RtVal, ToApp, WebUiPage, WireVal};
use tilo_render_protocol::patch::rich::{RichEdits, RichText};
use tilolang_tilo::action::EDIT_BLOCK_ACTION;
use tilolang_tilo::instance::{published_of, type_of};

const CHANGED: &str = "The note changed. Copy your edit before reopening it.";
const UNSAVED: &str = "This layout can’t be edited here. Copy your changes before leaving.";

impl WebUiPage {
    pub(crate) fn note_format(&self, origin: &Json) -> Option<String> {
        let (_, node) = self.window.find_node(origin["key"].as_str()?)?;
        let mut value = node.props.get("format")?;
        while let WireVal::Opt(Some(inner)) = value {
            value = inner;
        }
        if let WireVal::Text(command) = value {
            Some(command.clone())
        } else {
            None
        }
    }

    /// The DOM identifies the control the event came from. Resolve its actual
    /// receiver from the running view, never from the current sidebar selection.
    pub(crate) fn edit_note(
        &mut self,
        cmd: &Json,
        heading: Option<i64>,
    ) -> Result<Vec<Json>, String> {
        let key = cmd["key"].as_str().ok_or(CHANGED)?;
        let origin = &cmd["note"];
        let (level, node) = self.window.find_node(key).ok_or(CHANGED)?;
        let binding = node.binding.as_ref().ok_or(CHANGED)?;
        let instance = &self.protocol.instance;
        let body = match (instance.app(), binding.kind.as_deref()) {
            ("so.tilo.notes", Some("tl.so.tilo.notes.Note")) => "body",
            ("so.tilo.tasks", Some("tl.so.tilo.tasks.Task")) if heading.is_none() => "notes",
            _ => return Err(CHANGED.to_owned()),
        };
        if node.kind.rsplit('.').next() != Some("BlockEditor")
            || self.window.active_form().is_some()
            || self.window.active_ask().is_some()
        {
            return Err(CHANGED.to_owned());
        }
        let view = instance.view(level).ok_or(CHANGED)?;
        let (at, field) = view.borrow().bound_field_binding(key).ok_or(CHANGED)?;
        let host = instance.host().ok_or(CHANGED)?;
        let (kind, resource) = published_of(&host, &at).ok_or(CHANGED)?;
        if binding.kind.as_ref() != Some(&kind)
            || binding.field() != Some((&resource, &field))
            || origin["record"] != resource
            || origin["field"] != field
            || at.item.is_none()
            || view.borrow().capture_protected()
            || !host.reads_for(host.viewer())(&at)
            || !type_of(&host, &at.ty)
                .is_some_and(|ty| ty.fields.iter().any(|f| f.id == field && f.name == body))
        {
            return Err(CHANGED.to_owned());
        }
        let Some(RtVal::Rich(held)) = view.borrow().bound_value(key) else {
            return Err(CHANGED.to_owned());
        };
        // Nested blocks have different ordinals from the lines of the textarea.
        if held
            .blocks
            .iter()
            .any(|b| !b.children.is_empty() || b.text.contains('\n'))
        {
            return Err(UNSAVED.to_owned());
        }
        let before = origin["before"].as_str().ok_or(CHANGED)?;
        let text = cmd["text"].as_str().ok_or(CHANGED)?;
        if before == text && heading.is_none() {
            return Ok(Vec::new());
        }
        let Some(WireVal::Rich(base)) = self.window.bound_value(level, key) else {
            return Err(CHANGED.to_owned());
        };
        if !base
            .blocks
            .iter()
            .map(|b| &b.text)
            .eq(held.blocks.iter().map(|b| &b.text))
        {
            return Err(CHANGED.to_owned());
        }
        let (edits, place, old, new) = if let Some(level) = heading {
            let place = origin["place"]
                .as_u64()
                .and_then(|p| usize::try_from(p).ok())
                .ok_or(CHANGED)?;
            heading_edit(base, place, before, level)?
        } else {
            paragraph_edit(base.clone(), before, text)?
        };
        let action = EDIT_BLOCK_ACTION;
        let mut argument =
            serde_json::json!({"block":format!("{field}.{place}"), "before":old, "text":new});
        if let Some(level) = heading {
            argument
                .as_object_mut()
                .ok_or(CHANGED)?
                .insert("heading".into(), level.into());
        }
        // The normal local edit enforces the view's write boundary. Only an
        // applied gesture may enter the browser's signed action queue.
        let wanted = edits.now.clone();
        self.send_app(ToApp::EditRich {
            level,
            target: tilolang_tilo::instance::wire::resource(&at),
            key: key.to_owned(),
            edits,
            gesture: None,
            taken_at: None,
        });
        self.exchange();
        let shown = view.borrow();
        if shown.bound_field_binding(key) != Some((at, field))
            || !matches!(shown.bound_value(key), Some(RtVal::Rich(now))
                if now.blocks.get(place).map(|b| &b.text) == wanted.blocks.get(place).map(|b| &b.text)
                    && (heading.is_none() || tilolang_runtime::rich::wire_of(&now).blocks.get(place) == wanted.blocks.get(place)))
            || !self.take_pressed().is_empty()
        {
            return Err(CHANGED.to_owned());
        }
        // The mark offsets already refer to the text after this gesture.
        // Start the next keystroke from those exact offsets, without applying
        // the insertion to them twice. A later host hydration supersedes them.
        self.window
            .set_bound_local(level, key.to_owned(), WireVal::Rich(wanted));
        Ok(vec![serde_json::json!({
            "resource": resource, "action": action, "argument": argument
        })])
    }
}

fn heading_edit(
    base: &RichText,
    place: usize,
    before: &str,
    level: i64,
) -> Result<(RichEdits, usize, String, String), &'static str> {
    let mut now = base.clone();
    tilolang_tilo::paragraph::set_heading(
        now.blocks.get_mut(place).ok_or(CHANGED)?,
        before,
        level,
    )?;
    Ok((
        RichEdits {
            base: base.clone(),
            now,
            ..Default::default()
        },
        place,
        before.into(),
        before.into(),
    ))
}

// Compare the gesture with what the person actually saw. An unrelated
// paragraph can have changed in the live document while this field had focus.
fn paragraph_edit(
    base: RichText,
    before: &str,
    text: &str,
) -> Result<(RichEdits, usize, String, String), &'static str> {
    let old: Vec<_> = before.split('\n').collect();
    let next: Vec<_> = text.split('\n').collect();
    if old.len() != base.blocks.len().max(1) {
        return Err(CHANGED);
    }
    let room = old.len().min(next.len()).checked_sub(1).ok_or(CHANGED)?;
    let place = old
        .iter()
        .zip(&next)
        .take(room)
        .take_while(|(a, b)| a == b)
        .count();
    let tail = old
        .iter()
        .rev()
        .zip(next.iter().rev())
        .take(room.checked_sub(place).ok_or(CHANGED)?)
        .take_while(|(a, b)| a == b)
        .count();
    let was = old
        .get(place..old.len().checked_sub(tail).ok_or(CHANGED)?)
        .ok_or(CHANGED)?
        .join("\n");
    let written = next
        .get(place..next.len().checked_sub(tail).ok_or(CHANGED)?)
        .ok_or(CHANGED)?
        .join("\n");
    let end = base.blocks.len().checked_sub(tail).ok_or(CHANGED)?;
    let blocks = tilolang_tilo::paragraph::splice(
        base.blocks.get(place..end).ok_or(CHANGED)?,
        &was,
        &written,
    )?;
    let mut now = base.clone();
    now.blocks.splice(place..end, blocks);
    Ok((
        RichEdits {
            base,
            now,
            ..RichEdits::default()
        },
        place,
        was,
        written,
    ))
}
