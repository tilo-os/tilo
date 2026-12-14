//! Where the windows of this session are, as presence names them to the others: the app and record
//! each window shows, and the screen the person's windows are laid out on.

use tilo_server_protocol::live::{LiveLayout, LiveResource};
use tilo_session_core::desktop::host::records::{app_of, wire_document};
use ui::resource::DocumentId;

/// Who each window of this session is, by tab, as presence names records: the app and record each
/// window shows, and the digest presence names the record by. What places a person in the window
/// they work in, and a follower's view bringing it forward. A window whose app named none is read
/// from the shell's own tree; a page keeps no continuations, so it hands its own windows here and
/// names the people it reads by them the way a session does.
#[must_use]
pub fn bindings_of(
    tree: &tilo_desktop_model::Layout,
    windows: &[(tilo_desktop_model::TabId, Option<String>, String)],
) -> Vec<(tilo_desktop_model::TabId, String, String)> {
    windows
        .iter()
        .filter_map(|(tab, app, record)| {
            let record = live_record_as(tree, *tab, record, app.as_deref())?;
            let digest = hex::encode(record.short_digest());
            Some((*tab, record.app, digest))
        })
        .collect()
}

/// Where this person's windows are on their screen, as presence says it to the others: the windows
/// of `shown` that name a record, laid out in `area` by the rule every host places by, and which of
/// them the person works in. `None` while the surface shows no screen to place anything on.
#[must_use]
pub fn placed(
    area: Option<ui::kurbo::Rect>,
    shown: &[(tilo_desktop_model::TabId, ui::kurbo::Rect)],
    resource_of: impl Fn(tilo_desktop_model::TabId) -> Option<(String, String)>,
    focused: Option<tilo_desktop_model::TabId>,
) -> Option<LiveLayout> {
    let windows: Vec<(LiveResource, [f64; 4], bool)> = shown
        .iter()
        .filter_map(|&(tab, rect)| {
            let (app, record) = resource_of(tab)?;
            Some((
                LiveResource { app, record },
                [rect.x0, rect.y0, rect.x1, rect.y1],
                focused == Some(tab),
            ))
        })
        .collect();
    let area = area?;
    LiveLayout::place([area.x0, area.y0, area.x1, area.y1], &windows)
}

/// What the window `tab` shows, as presence names it to the others: the app it runs and its
/// record's wire spelling ([`wire_document`]), the spelling a receiver matches against its own
/// records. `None` for a window that runs no app, or shows a record this session does not know yet.
/// The app is said by whoever knows it: a window drawn by its app's own surface names no app in
/// the layout, and its app is what told the session what it shows.
pub(crate) fn live_record_as(
    tree: &tilo_desktop_model::Layout,
    tab: tilo_desktop_model::TabId,
    record: &str,
    app: Option<&str>,
) -> Option<LiveResource> {
    let app = app
        .map(str::to_owned)
        .or_else(|| app_of(tree, tab).map(str::to_owned))?;
    // What this window is reading is local to its page engine. An agent's presence
    // uses this same route to name the page, so keep both the title and the record
    // (and the person's selection in it) off the shared presence board.
    if tilo_desktop_model::window_share::page_window(&app) {
        return None;
    }
    let record = DocumentId::parse(record)
        .map_or_else(|| record.to_owned(), |id| wire_document(&id).to_owned());
    Some(LiveResource { app, record })
}
