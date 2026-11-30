//! A window of an app opened on the layout by someone other than the person arranging it: an
//! agent's "show this", or a window a member's open asks another device for.
//!
//! The window becomes a tab of the layout's first workspace, beside the window in front, its ids in
//! its author's own share of the id space so two devices opening at once never take the same one.
//! A record a window already shows is left where the people put it. Records are named as every page
//! notes its windows' (the record's wire spelling, the empty one for an app's primary record) and
//! told apart by their app as well.

use tilo_desktop_model::commands::{
    DesktopCommand, OpenContext, apply_command, namespace_counter, open_app_placement,
};
use tilo_desktop_model::{IdMinter, Layout, TabId, TileContent};

use crate::{Applied, Applying};

/// Open a window of `app` titled `title` on `record` on `tree`, as [`crate::LayoutAction::OpenWindow`]
/// does.
pub(crate) fn open_window(
    tree: &mut Layout,
    applying: &Applying<'_>,
    (app, title, record): (&str, &str, &str),
) -> Result<Applied, String> {
    if shown_at(tree, applying.records, app, record).is_some()
        || (record.is_empty() && opening(tree, applying.records, app))
    {
        return Ok(Applied::default());
    }
    let workspace = tree
        .workspaces
        .first_mut()
        .ok_or("the workspace's layout holds no workspace")?;
    let at = OpenContext::default();
    let placement = open_app_placement(workspace, &at, |_| true)
        .map_err(|error| format!("the layout has no place for the window: {error:?}"))?;
    let salt = salt_of(applying.author);
    let mut ids = IdMinter::resume(salt, namespace_counter(workspace, salt, 1));
    let mut opened = None;
    apply_command(
        workspace,
        &DesktopCommand::OpenTab {
            app: app.to_owned(),
            placement,
        },
        &mut || ids.mint_in_namespace(),
        &mut |app, tab| {
            opened = Some(tab);
            Ok((
                title.to_owned(),
                TileContent::LocalApp {
                    app_id: app.to_owned(),
                    label: title.to_owned(),
                    note: String::new(),
                },
            ))
        },
    )
    .map_err(|error| format!("the layout has no place for the window: {error:?}"))?;
    let opened = opened.ok_or("the layout has no place for the window: no tab was opened")?;
    Ok(Applied {
        changed: true,
        shows: vec![(opened, record.to_owned())],
        opened: Some(opened),
        closed: None,
        // The window just opened comes forward for its author, as one a person opens does.
        front: Some(opened),
    })
}

/// The window of `tree` that shows `app`'s `record`: the record and the app its window runs both,
/// since the primary record of every app is spelled the same (empty).
fn shown_at(tree: &Layout, records: &[(TabId, String)], app: &str, record: &str) -> Option<TabId> {
    records
        .iter()
        .find(|(tab, shown)| {
            shown == record
                && tree.tab(*tab).is_some_and(|tab| {
                    matches!(&tab.tile, TileContent::LocalApp { app_id, .. } if app_id == app)
                })
        })
        .map(|(tab, _)| *tab)
}

/// Whether a window of `app` stands on `tree` with no record noted for it yet: a window still
/// opening, whose app has not bound what it shows. An app opens its primary record when nothing
/// names another, so that window is about to show it: a person whose window loads slowly is not
/// given a second one beside it.
fn opening(tree: &Layout, records: &[(TabId, String)], app: &str) -> bool {
    tree.workspaces.iter().any(|workspace| {
        workspace.tabs().any(|tab| {
            matches!(&tab.tile, TileContent::LocalApp { app_id, .. } if app_id == app)
                && !records.iter().any(|(noted, _)| *noted == tab.id)
        })
    })
}

/// `author`'s share of the layout's id space: FNV-1a folded to 16 bits, never `0` or the reserved
/// namespace.
fn salt_of(author: &str) -> u16 {
    let mut hash: u32 = 0x811c_9dc5;
    for byte in author.bytes() {
        hash ^= u32::from(byte);
        hash = hash.wrapping_mul(0x0100_0193);
    }
    let folded = (hash >> 16) ^ (hash & 0xffff);
    tilo_desktop_model::ids::device_salt(u16::try_from(folded).unwrap_or(1))
}
