//! An action applied to the layout's documents: the layout the workspace shares, read, changed by
//! [`crate::apply`] and written back as one change by its author, with what the layout notes of its
//! windows (the record each shows, whose it is, and the agent run that opened it) kept with them;
//! and the author's own view of it ([`tilo_desktop_model::person_view`]), where the window the
//! action brings in front is kept. Which window a person looks at is theirs: every device of theirs
//! shows it, and no one else's layout moves.

use automerge::AutoCommit;
use tilo_desktop_model::person_view::{self, PersonView};
use tilo_desktop_model::shared_resource;

use crate::{Applying, LayoutAction};

/// Why an action was not applied to a layout's document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotApplied {
    /// The document holds no layout: no page showing the workspace has started one yet.
    NoLayout,
    /// The action names something the layout does not hold, or asks for what it may not do.
    Refused(String),
    /// The layout with the change did not write.
    Unwritten(String),
}

impl std::fmt::Display for NotApplied {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoLayout => f.write_str("the workspace has no layout yet: no page has shown it"),
            Self::Refused(why) => f.write_str(why),
            Self::Unwritten(why) => write!(f, "the layout with the change did not write: {why}"),
        }
    }
}

/// What an action wrote: the change of the layout the workspace shares, and the change of its
/// author's view of it. `None` where it changed nothing there.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Written {
    /// The change of the shared layout.
    pub layout: Option<Vec<u8>>,
    /// The change of the author's view of the layout, kept in their own
    /// [`person_view::resource_of`] record.
    pub view: Option<Vec<u8>>,
}

impl Written {
    /// Whether the action wrote anything.
    #[must_use]
    pub const fn is_nothing(&self) -> bool {
        self.layout.is_none() && self.view.is_none()
    }
}

/// The changes that make `action` of `layout` and of `view`, its author's view of it (a document of
/// their own; an empty one where they keep none yet), as `applying.author`'s at `time` (seconds
/// since the epoch). An action naming a window the layout no longer holds (closed already, by
/// someone else or on another device) changes nothing: the caller saw the layout a moment ago.
/// `applying.records` is ignored: the document's own notes are used.
///
/// # Errors
/// Why the action was not applied ([`NotApplied`]).
pub fn apply_to_document(
    layout: &AutoCommit,
    view: &AutoCommit,
    action: &LayoutAction,
    applying: &Applying<'_>,
    time: i64,
) -> Result<Written, NotApplied> {
    let mut doc = layout.clone();
    let mut desktop = shared_resource::read(&doc, None).ok_or(NotApplied::NoLayout)?;
    if action
        .window()
        .is_some_and(|window| desktop.tree.tab(window).is_none())
    {
        return Ok(Written::default());
    }
    let records = desktop.records.clone();
    let applied = crate::apply(
        &mut desktop.tree,
        action,
        &Applying {
            records: &records,
            ..*applying
        },
    )
    .map_err(NotApplied::Refused)?;
    let author = applying.author;
    let view = match applied.front {
        Some(front) => written_view(
            view,
            &desktop.tree,
            front,
            &|doc: &AutoCommit| person_view::change_message(author, doc),
            time,
        )?,
        None => None,
    };
    if !applied.changed {
        return Ok(Written { layout: None, view });
    }
    if let Some(closed) = applied.closed {
        desktop.records.retain(|(shown, _)| *shown != closed);
        desktop.authors.remove(&closed);
        desktop.opened_by.remove(&closed);
    }
    for (window, record) in &applied.shows {
        desktop.records.retain(|(shown, _)| shown != window);
        desktop.records.push((*window, record.clone()));
    }
    desktop.records.sort_unstable();
    if let Some(opened) = applied.opened {
        // The window is its author's to close, as anyone's window is theirs; the agent run says
        // their agent opened it.
        desktop.authors.insert(opened, author.to_owned());
        if let LayoutAction::OpenWindow {
            opened_by: Some(opened_by),
            ..
        } = action
        {
            desktop.opened_by.insert(opened, opened_by.clone());
        }
    }
    let before = doc.get_heads();
    doc.set_actor(automerge::ActorId::from(author.as_bytes()));
    shared_resource::write(&mut doc, &desktop)
        .map_err(|error| NotApplied::Unwritten(error.to_string()))?;
    shared_resource::commit_change(&mut doc, author, time, None);
    // What is in front is no part of the shared layout: an action that only brought a window
    // forward leaves it as it was.
    let layout = (doc.get_heads() != before).then(|| doc.save_after(&before));
    Ok(Written { layout, view })
}

/// The change of `view`, a person's view of the layout, that brings the window `front` of `tree`
/// in front, committed with the message `message` makes of it: their edit
/// ([`person_view::change_message`]), or one that keeps the press they signed for it
/// ([`person_view::pressed_change_message`]). `None` when it was in front already.
///
/// # Errors
/// The view did not write.
pub fn written_view(
    view: &AutoCommit,
    tree: &tilo_desktop_model::Layout,
    front: tilo_desktop_model::TabId,
    message: &dyn Fn(&AutoCommit) -> String,
    time: i64,
) -> Result<Option<Vec<u8>>, NotApplied> {
    let mut doc = view.clone();
    let mut person = PersonView::read(&doc);
    if !person.bring_forward(tree, front) {
        return Ok(None);
    }
    let before = doc.get_heads();
    let unwritten = |error: automerge::AutomergeError| NotApplied::Unwritten(error.to_string());
    if !person.write(&mut doc).map_err(unwritten)? {
        return Ok(None);
    }
    let message = message(&doc);
    doc.commit_with(
        automerge::transaction::CommitOptions::default()
            .with_message(message)
            .with_time(time),
    );
    Ok(Some(doc.save_after(&before)))
}
