//! What each action does to the layout's tree.

use crate::{
    FloatPlace, GroupId, Layout as Tree, LayoutKind, Strip, StripId, Tab, TabId, TileContent,
    WindowGroup, WindowWidth, Workspace, WorkspaceId,
};

use super::{Applied, Applying, LayoutAction, Shows, canvas_size};

/// Make the place `place` the one in front of `tree`: its workspace, its strip, its window and
/// its tab, as a focus of it would.
pub(crate) fn bring_to_front(tree: &mut Tree, place: TabId) {
    let found = tree.workspaces.iter().find_map(|workspace| {
        workspace.strips.iter().find_map(|strip| {
            strip
                .window_groups
                .iter()
                .find(|group| group.tabs.iter().any(|tab| tab.id == place))
                .map(|group| (workspace.id(), strip.id, group.id))
        })
    });
    let Some((workspace, strip, group)) = found else {
        return;
    };
    tree.active = workspace;
    tree.active_strip.insert(workspace, strip);
    tree.set_active_group(strip, group);
    if let Some(held) = tree
        .workspaces
        .iter_mut()
        .flat_map(|workspace| &mut workspace.strips)
        .flat_map(|strip| &mut strip.window_groups)
        .find(|held| held.id == group)
    {
        held.activate_tab(place);
    }
}

/// One change of `tree`, as `action` names it: what [`super::apply`] does to the tree, and the
/// record side of the change it reports.
pub(crate) fn change(
    tree: &mut Tree,
    action: &LayoutAction,
    applying: &Applying<'_>,
) -> Result<Applied, String> {
    let applied = change_only(tree, action, applying)?;
    if applied.changed {
        // Every window on the layout has a place: a window an action left without one (a strip's
        // first, a window of its own) is placed as a command places one, and a place whose window
        // left goes with it. The shell lays every tree it takes up the same way, so what it shows
        // and what the daemon writes are the same layout.
        for workspace in &mut tree.workspaces {
            workspace.forget_gone_places();
            let crate::Workspace { strips, layout, .. } = workspace;
            layout.place_missing(strips);
        }
    }
    Ok(applied)
}

/// [`change`] without the places it settles afterwards.
fn change_only(
    tree: &mut Tree,
    action: &LayoutAction,
    applying: &Applying<'_>,
) -> Result<Applied, String> {
    let by_the_person = applying.by_the_person;
    let changed = match action {
        LayoutAction::Move {
            place,
            row,
            before,
            strip,
            window,
        } => {
            let changed = move_place(
                tree,
                *place,
                StripId(*row),
                *before,
                *strip,
                *window == Some(true),
                by_the_person,
            )?;
            // A place the person moved comes to the front with the window it went into.
            return Ok(Applied {
                changed,
                front: (changed && by_the_person).then_some(*place),
                ..Applied::default()
            });
        }
        LayoutAction::Resize { strip, permille } => resize(tree, *strip, *permille),
        LayoutAction::Maximize { strip, maximized } => {
            maximize(tree, *strip, *maximized, by_the_person)?
        }
        LayoutAction::Size {
            place,
            width,
            height,
        } => size(tree, *place, clamp_side(*width), clamp_side(*height))?,
        LayoutAction::Drawn { place, height } => drawn(tree, *place, clamp_side(*height))?,
        LayoutAction::Close { place } => {
            close(tree, *place)?;
            return Ok(Applied {
                changed: true,
                closed: Some(*place),
                ..Applied::default()
            });
        }
        LayoutAction::RemoveRow { row } => remove_row(tree, *row)?,
        LayoutAction::Activate { place } => {
            return Ok(Applied {
                changed: activate(tree, *place)?,
                front: Some(*place),
                ..Applied::default()
            });
        }
        LayoutAction::Pin { place, pinned } => pin(tree, *place, *pinned)?,
        LayoutAction::Position { place, x, y } => {
            position(tree, *place, clamp_coord(*x), clamp_coord(*y))?
        }
        // Resolved into a `Place` at invocation, where the system's search and what is published
        // now are; the record never holds the words.
        LayoutAction::PlaceFound { .. } => {
            return Err("a place found by text is resolved before it reaches the record".into());
        }
        LayoutAction::Place { .. } => return place(tree, action, applying),
        LayoutAction::Float { place, float } => float_place(tree, *place, *float)?,
        // Resolved into the `Place` (or `Activate`) it makes before it reaches the record, where
        // the layout's ids and the place it stands beside are known.
        LayoutAction::Open { .. } => {
            return Err(
                "an open is resolved into the place it makes before it reaches the record".into(),
            );
        }
        LayoutAction::Snap { place, row, before } => {
            let changed = snap_back(tree, *place, *row, *before, by_the_person)?;
            // A window the person let go into a row comes to the front there.
            return Ok(Applied {
                changed,
                front: (changed && by_the_person && row.is_some()).then_some(*place),
                ..Applied::default()
            });
        }
        LayoutAction::Show {
            place,
            resource,
            view,
        } => {
            let changed = show_at(tree, applying.shows, *place, resource, view)?;
            return Ok(Applied {
                changed,
                shows: vec![(*place, resource.clone())],
                ..Applied::default()
            });
        }
        // Resolved where the app's own search action is, never in the record.
        LayoutAction::RetryQuery { .. } => {
            return Err("a retried search is resolved before it reaches the record".into());
        }
        LayoutAction::OpenWindow {
            app,
            title,
            record,
            opened_by: _,
        } => return super::window::open_window(tree, applying, (app, title, record)),
    };
    Ok(Applied {
        changed,
        ..Applied::default()
    })
}

/// Stand a resource on the canvas, as [`LayoutAction::Place`] asks.
fn place(
    tree: &mut Tree,
    action: &LayoutAction,
    applying: &Applying<'_>,
) -> Result<Applied, String> {
    let LayoutAction::Place {
        workspace,
        row,
        strip,
        place,
        resource,
        view,
        x,
        y,
        width,
        height,
        float,
        hugs,
    } = action
    else {
        return Err("not a place".into());
    };
    let changed = place_at(
        tree,
        applying.shows,
        Placed {
            workspace: *workspace,
            row: *row,
            strip: *strip,
            place: *place,
            resource,
            view,
            x: *x,
            y: *y,
            width: *width,
            height: *height,
            float: *float,
            hugs: *hugs,
        },
    )?;
    // A place the person puts on the layout comes to the front in the same change, so the shell
    // shows what just arrived; one an agent puts beside its turn leaves the keyboard where the
    // person has it.
    let front = changed && applying.by_the_person;
    if front {
        bring_to_front(tree, *place);
    }
    Ok(Applied {
        changed,
        shows: vec![(*place, resource.clone())],
        front: front.then_some(*place),
        ..Applied::default()
    })
}

/// Give the strip `strip` the width `permille` of the workspace asks for. Whether the layout
/// changed.
fn resize(tree: &mut Tree, strip: GroupId, permille: u32) -> bool {
    let Some(group) = group_mut(tree, strip) else {
        return false;
    };
    let width = WindowWidth::Fraction(permille);
    let changed = group.width != width;
    group.width = width;
    changed
}

/// Maximize the strip `strip` (`maximized`), or restore it beside its row's other windows.
/// Whether the layout changed.
fn maximize(
    tree: &mut Tree,
    strip: GroupId,
    maximized: bool,
    by_the_person: bool,
) -> Result<bool, String> {
    let group =
        group_mut(tree, strip).ok_or_else(|| "that strip is not in the layout".to_owned())?;
    let changed = group.maximized != maximized;
    group.maximized = maximized;
    if by_the_person
        && maximized
        && let Some(row) = tree.beside_independent_reader(strip)
    {
        tree.set_active_group(row, strip);
        return Ok(true);
    }
    Ok(changed)
}

/// Close the place `place`; its window goes with it. Whether the layout changed.
fn close(tree: &mut Tree, place: u64) -> Result<bool, String> {
    if tree.close_tab(place).is_some() {
        Ok(true)
    } else {
        Err("that place is not in the layout".into())
    }
}

/// Remove the empty row `row` from its workspace, as a strip's own menu does. A row holding a
/// window, or a workspace's only row, is refused. Whether the layout changed.
fn remove_row(tree: &mut Tree, row: u64) -> Result<bool, String> {
    let strip = crate::StripId(row);
    for workspace in &mut tree.workspaces {
        let Some(at) = workspace.strips.iter().position(|held| held.id == strip) else {
            continue;
        };
        if workspace
            .strips
            .get(at)
            .is_some_and(|held| !held.window_groups.is_empty())
        {
            return Err("the row still holds a window".into());
        }
        if workspace.strips.len() <= 1 {
            return Err("a workspace keeps its last row".into());
        }
        workspace.strips.remove(at);
        return Ok(true);
    }
    Err("that row is not in the layout".into())
}

/// Bring the place `place` in front: its tab in front of its window, its window in front of its
/// strip, its strip and its workspace forward, as a press on its bar does. Whether the layout
/// changed; a place in front already is no change.
fn activate(tree: &mut Tree, place: u64) -> Result<bool, String> {
    let Some((workspace, row, group, _)) = locate(tree, place) else {
        return Err("that place is not in the layout".into());
    };
    let in_front = tree.workspaces.get(workspace).is_some_and(|held| {
        let Some(strip) = held.strips.get(row) else {
            return false;
        };
        tree.active == held.id()
            && tree.active_strip.get(&held.id()) == Some(&strip.id)
            && strip
                .window_groups
                .get(group)
                .is_some_and(|window| window.active_tab == place)
    });
    if in_front {
        return Ok(false);
    }
    bring_to_front(tree, place);
    Ok(true)
}

/// Pin the place `place` (`pinned`), so an agent's layout leaves it alone, or unpin it.
/// Whether the layout changed.
fn pin(tree: &mut Tree, place: u64, pinned: bool) -> Result<bool, String> {
    let Some(tab) = group_holding(tree, place)
        .and_then(|held| held.tabs.iter_mut().find(|tab| tab.id == place))
    else {
        return Err("that place is not in the layout".into());
    };
    let changed = tab.pinned != pinned;
    tab.pinned = pinned;
    Ok(changed)
}

/// Move the place `place` to `(x, y)` on its workspace's canvas. Whether the layout changed.
fn position(tree: &mut Tree, place: u64, x: i32, y: i32) -> Result<bool, String> {
    let (held, group) = holding(tree, place)?;
    Ok(held.layout.set_position(group, x, y))
}

/// Give the place `place` the canvas size `width` × `height`; whether the shell changed.
fn size(tree: &mut Tree, place: u64, width: u32, height: u32) -> Result<bool, String> {
    let Some((workspace, row, group, _)) = locate(tree, place) else {
        return Err("that place is not in the layout".into());
    };
    let Some(held) = tree.workspaces.get_mut(workspace) else {
        return Err("that place is not in the layout".into());
    };
    let Some(id) = held
        .strips
        .get(row)
        .and_then(|strip| strip.window_groups.get(group))
        .map(|group| group.id)
    else {
        return Err("that place is not in the layout".into());
    };
    Ok(held.layout.set_size(id, width, height))
}

/// Report how tall the hugging place `place` is drawn now, `height` canvas pixels: view state the
/// person's own canvas sends, never an arranging step. Whether the layout changed.
fn drawn(tree: &mut Tree, place: u64, height: u32) -> Result<bool, String> {
    let (held, group) = holding(tree, place)?;
    Ok(held.layout.set_drawn_height(group, height))
}

/// Float the place `place` above its workspace's windows at `float` .
fn float_place(tree: &mut Tree, place: u64, float: FloatPlace) -> Result<bool, String> {
    let (held, group) = holding(tree, place)?;
    Ok(held.layout.set_float(group, Some(float)))
}

/// Snap the floating place `place` back among its workspace's windows. When a drop named a row,
/// its window goes into that row whole, as a window of its own in the gap the drop named: before
/// the window holding the place `before`, or after the row's last. Left out, it returns to the
/// strip it stands in, unchanged. Whether the layout changed.
fn snap_back(
    tree: &mut Tree,
    place: u64,
    row: Option<u64>,
    before: Option<u64>,
    by_the_person: bool,
) -> Result<bool, String> {
    let (held, group) = holding(tree, place)?;
    let mut changed = held.layout.set_float(group, None);
    if let Some(row) = row {
        changed |= move_window(tree, group, StripId(row), before, by_the_person)?;
    }
    Ok(changed)
}

/// Move the window `group` whole into the row `row` of its workspace, before the window holding
/// the place `before` or after the row's last, as its own window. A window holding a place the
/// person pinned stays where it is unless they moved it themselves. Whether it moved.
fn move_window(
    tree: &mut Tree,
    group: GroupId,
    row: StripId,
    before: Option<u64>,
    by_the_person: bool,
) -> Result<bool, String> {
    let gone = "that window is not in the layout";
    let held = tree
        .workspaces
        .iter_mut()
        .find(|held| {
            held.strips
                .iter()
                .any(|strip| strip.window_groups.iter().any(|window| window.id == group))
        })
        .ok_or(gone)?;
    let windows = || held.strips.iter().flat_map(|strip| &strip.window_groups);
    let pinned = windows()
        .find(|window| window.id == group)
        .is_some_and(|window| window.tabs.iter().any(|tab| tab.pinned));
    if !by_the_person && pinned {
        return Err("the person pinned that place: it stays where it is".into());
    }
    let before = before
        .map(|place| {
            windows()
                .find(|window| window.tabs.iter().any(|tab| tab.id == place))
                .map(|window| window.id)
                .ok_or("that place is not in the layout")
        })
        .transpose()?;
    if before == Some(group) {
        return Ok(false);
    }
    let order = |held: &Workspace| -> Vec<(StripId, GroupId)> {
        held.strips
            .iter()
            .flat_map(|strip| {
                strip
                    .window_groups
                    .iter()
                    .map(|window| (strip.id, window.id))
            })
            .collect()
    };
    let was = order(held);
    crate::commands::apply_command(
        held,
        &crate::commands::DesktopCommand::MoveGroup {
            group,
            strip: row.0,
            before,
        },
        &mut || Err("a move mints nothing".into()),
        &mut |_, _| Err("a move opens no window".into()),
    )?;
    let moved = order(held) != was;
    if moved && by_the_person {
        let workspace = held.id();
        tree.active_strip.insert(workspace, row);
        tree.set_active_group(row, group);
    }
    Ok(moved)
}

/// The workspace of `tree` holding the window `place`, and the group it stands in.
fn holding(tree: &mut Tree, place: u64) -> Result<(&mut Workspace, GroupId), String> {
    tree.workspaces
        .iter_mut()
        .find_map(|held| {
            let group = held
                .strips
                .iter()
                .flat_map(|strip| &strip.window_groups)
                .find(|group| group.tabs.iter().any(|tab| tab.id == place))?
                .id;
            Some((held, group))
        })
        .ok_or_else(|| "that place is not in the layout".to_owned())
}

/// The window `place` and where it stands in `tree`: its workspace, its row,
/// its group and its index in that group.
pub fn locate(tree: &Tree, place: u64) -> Option<(usize, usize, usize, usize)> {
    tree.workspaces
        .iter()
        .enumerate()
        .find_map(|(workspace, held)| {
            held.strips.iter().enumerate().find_map(|(row, strip)| {
                strip
                    .window_groups
                    .iter()
                    .enumerate()
                    .find_map(|(group, held)| {
                        held.tabs
                            .iter()
                            .position(|tab| tab.id == place)
                            .map(|at| (workspace, row, group, at))
                    })
            })
        })
}

/// The group holding the window `place` of `tree` , wherever it stands.
fn group_holding(tree: &mut Tree, place: u64) -> Option<&mut WindowGroup> {
    tree.workspaces
        .iter_mut()
        .flat_map(|workspace| &mut workspace.strips)
        .flat_map(|strip| &mut strip.window_groups)
        .find(|held| held.tabs.iter().any(|tab| tab.id == place))
}

/// The group `id` of `tree` , wherever it stands.
fn group_mut(tree: &mut Tree, id: GroupId) -> Option<&mut WindowGroup> {
    tree.workspaces
        .iter_mut()
        .flat_map(|workspace| &mut workspace.strips)
        .flat_map(|strip| &mut strip.window_groups)
        .find(|held| held.id == id)
}

/// Move the window `place` into the row `row` of its workspace, before the window `before` or last,
/// as arranging does: into the group holding `before` , else the row's last, else one derived from
/// the row so two devices making one at once agree. When `strip` names a strip of that row, the
/// window becomes a tab of it, in front (which is how a strip of several places is made: shell.md
/// §2). When `own_window` is set, the tab stands as a window of its own before the window holding
/// `before` (or at the row's end), its other tabs left behind: the place a person lets a tab go in
/// the gap between two windows. A window the person pinned stays where it is unless they moved it
/// themselves.
fn move_place(
    tree: &mut Tree,
    place: u64,
    row: StripId,
    before: Option<u64>,
    strip: Option<u64>,
    own_window: bool,
    by_the_person: bool,
) -> Result<bool, String> {
    let Some((workspace, from, group, at)) = locate(tree, place) else {
        return Err("that place is not in the layout".into());
    };
    let taken = "that place is not in the layout";
    let Some(held) = tree.workspaces.get_mut(workspace) else {
        return Err(taken.into());
    };
    let pinned = held
        .strips
        .get(from)
        .and_then(|strip| strip.window_groups.get(group))
        .and_then(|group| group.tabs.get(at))
        .is_some_and(|tab| tab.pinned);
    if !by_the_person && pinned {
        return Err("the person pinned that place: it stays where it is".into());
    }
    // A place moves within its workspace: a row of another one is no row of its own. A strip names
    // where the place lands, so a strip of another row names the row it stands in.
    let Some(row) = held.strips.iter().position(|held| held.id == row) else {
        return Err("that row is not in the layout".into());
    };
    let row = strip
        .and_then(|strip| {
            held.strips
                .iter()
                .position(|held| held.window_groups.iter().any(|group| group.id == strip))
        })
        .unwrap_or(row);
    let Some(from_strip) = held.strips.get_mut(from) else {
        return Err(taken.into());
    };
    let Some(source) = from_strip.window_groups.get_mut(group) else {
        return Err(taken.into());
    };
    let tab = source.tabs.remove(at);
    if source.tabs.is_empty() {
        from_strip.window_groups.remove(group);
        // The window left the layout with its last place: its place and float go with it.
        held.forget_gone_places();
    }
    let workspace_id = held.id();
    let Some(target) = held.strips.get_mut(row) else {
        return Err("that row is not in the layout".into());
    };
    let groups = &mut target.window_groups;
    let into = if own_window {
        stand_alone(groups, target.id, before, place, group, tab.id)
    } else {
        let holds = |group: &WindowGroup| {
            strip.is_some_and(|strip| group.id == strip)
                || before.is_some_and(|before| group.tabs.iter().any(|tab| tab.id == before))
        };
        let into = groups
            .iter()
            .position(holds)
            .or_else(|| groups.len().checked_sub(1));
        if let Some(into) = into {
            into
        } else {
            groups.push(WindowGroup {
                id: strip
                    .unwrap_or_else(|| target.id.0.wrapping_mul(31).wrapping_add(1) & PEER_MASK),
                tabs: Vec::new(),
                active_tab: tab.id,
                width: WindowWidth::Normal,
                maximized: false,
                focus_history: Vec::new(),
            });
            groups.len().saturating_sub(1)
        }
    };
    let Some(group) = target.window_groups.get_mut(into) else {
        return Err(taken.into());
    };
    let id = tab.id;
    if own_window {
        group.tabs.push(tab);
    } else {
        let at = before
            .and_then(|before| group.tabs.iter().position(|held| held.id == before))
            .unwrap_or(group.tabs.len());
        group.tabs.insert(at, tab);
    }
    group.activate_tab(id);
    // A place the person moved comes to the front with the window it went into, as one they
    // open does.
    if by_the_person {
        let (row, into) = (target.id, group.id);
        tree.active_strip.insert(workspace_id, row);
        tree.set_active_group(row, into);
    }
    Ok(true)
}

/// Stand the place `place` in a window of its own among a row's `groups`: before the window holding
/// `before` — the window the place it let go names, or where the window it came from stood when a
/// tab named its own window and went with its last place — else at the row's end. `from` is the
/// window the place came from, as `groups` stood before it went, and `active` is the place the new
/// window shows. The window's index.
fn stand_alone(
    groups: &mut Vec<WindowGroup>,
    row: StripId,
    before: Option<u64>,
    place: u64,
    from: usize,
    active: u64,
) -> usize {
    let at = if before.is_some_and(|before| before == place) {
        from.min(groups.len())
    } else {
        before
            .and_then(|before| {
                groups
                    .iter()
                    .position(|group| group.tabs.iter().any(|held| held.id == before))
            })
            .unwrap_or(groups.len())
    };
    groups.insert(
        at,
        WindowGroup {
            id: row
                .0
                .wrapping_mul(31)
                .wrapping_add(u64::try_from(groups.len()).unwrap_or(0).wrapping_add(1))
                & PEER_MASK,
            tabs: Vec::new(),
            active_tab: active,
            width: WindowWidth::Normal,
            maximized: false,
            focus_history: Vec::new(),
        },
    );
    at
}

/// What [`change`] is asked to place: the resource `resource` , through `view` , as the place
/// `place` in its own strip `strip` of the row `row` of `workspace` , at `(x, y)` canvas pixels,
/// `width` by `height` — or floating above them at `float` .
#[derive(Clone, Copy)]
struct Placed<'a> {
    workspace: WorkspaceId,
    row: u64,
    strip: u64,
    place: u64,
    resource: &'a str,
    view: &'a str,
    x: i64,
    y: i64,
    width: i64,
    height: i64,
    float: Option<FloatPlace>,
    hugs: bool,
}

/// Stand `asked` on the canvas as one of its published views: a window of the
/// resource's app, at the place it asked for (shell.md §8). A `strip` that
/// names a strip already on the layout puts the place in it as a tab, in front,
/// rather than in a strip of its own: how a person, an agent and the REPL open
/// something as a tab of the strip they are in. Whether the layout changed.
fn place_at(tree: &mut Tree, shows: Shows<'_>, asked: Placed<'_>) -> Result<bool, String> {
    let resource = asked.resource.trim();
    if resource.is_empty() {
        return Err("a place names the resource it shows".into());
    }
    let resolved =
        shows(resource, asked.view).ok_or_else(|| format!("nothing published is `{resource}`"))?;
    let taken = "that workspace is not on this layout, or that place is taken";
    if locate(tree, asked.place).is_some() {
        return Err(taken.into());
    }
    // The strip the place would take for its own is this workspace's, or a new one: a strip another
    // workspace holds is no strip of this layout for this place. A strip on this layout is joined as a
    // tab below, whichever workspace and row it stands in.
    let on_layout = tree.workspaces.iter().any(|held| {
        held.strips.iter().any(|strip| {
            strip
                .window_groups
                .iter()
                .any(|group| group.id == asked.strip)
        })
    });
    let Some(workspace) = tree
        .workspaces
        .iter_mut()
        .find(|held| held.id() == asked.workspace)
    else {
        return Err(taken.into());
    };
    if on_layout
        && !workspace.strips.iter().any(|strip| {
            strip
                .window_groups
                .iter()
                .any(|group| group.id == asked.strip)
        })
    {
        return Err(taken.into());
    }
    let id = asked.place;
    let view = resolved.view;
    let window = Tab {
        id,
        title: resolved.title,
        tile: TileContent::LocalApp {
            app_id: resolved.app,
            label: resolved.label,
            note: String::new(),
        },
        app_title: None,
        view,
        pinned: false,
    };
    // A strip already on the layout takes the place as a tab, in front: the window it is stands in
    // front showing the place just added. A strip the caller named is found wherever it stands, so
    // a place named into another row's strip joins that strip rather than taking its id.
    let held_elsewhere = workspace.strips.iter().enumerate().find_map(|(at, strip)| {
        strip
            .window_groups
            .iter()
            .any(|group| group.id == asked.strip)
            .then_some(at)
    });
    if let Some(at) = held_elsewhere {
        join_strip(workspace, at, asked.strip, window, taken)?;
        float_new(workspace, asked.strip, asked.float);
        return Ok(true);
    }
    let row = if let Some(row) = workspace
        .strips
        .iter()
        .position(|strip| strip.id == StripId(asked.row))
    {
        row
    } else {
        workspace.strips.push(Strip::new(StripId(asked.row), ""));
        workspace.strips.len().saturating_sub(1)
    };
    let Some(strip) = workspace.strips.get_mut(row) else {
        return Err(taken.into());
    };
    strip.window_groups.push(WindowGroup {
        id: asked.strip,
        tabs: vec![window],
        active_tab: id,
        width: WindowWidth::Normal,
        maximized: false,
        focus_history: Vec::new(),
    });
    // A floated place stands above the windows, not on the canvas: kept in its strip's place,
    // snapping it back is exact.
    if asked.float.is_some() {
        float_new(workspace, asked.strip, asked.float);
        return Ok(true);
    }
    // It stands on the canvas, so the workspace shows its canvas: the person
    // sees what they placed. A place never covers one already there: it takes
    // the free space nearest the point it was asked for (`canvas.md` §6,
    // `Layout::free_place_near`), so two places at one point, or two
    // closer together than a frame is wide, stand clear of each other. The
    // frame it stands in is the size it asks for, so the free space is that
    // size.
    let (width, height, hugs) = canvas_size(asked.width, asked.height, asked.hugs);
    let place = workspace.layout.free_place_near(
        (clamp_coord(asked.x), clamp_coord(asked.y)),
        width,
        height,
        None,
    );
    let place = if hugs { place.hugging() } else { place };
    workspace.layout.places.insert(asked.strip, place);
    workspace.layout.kind = LayoutKind::Canvas;
    Ok(true)
}

/// The place `place` shows the resource `resource` through `view` (empty for its primary one),
/// keeping its id, its strip and its place on the canvas. What a canvas query's place becomes
/// when the app answered it: the same place, now the found resource, so Undo puts the query
/// back. Whether the layout changed; a place already showing that resource through that view is
/// no change.
fn show_at(
    tree: &mut Tree,
    shows: Shows<'_>,
    place: u64,
    resource: &str,
    view: &str,
) -> Result<bool, String> {
    let resource = resource.trim();
    if resource.is_empty() {
        return Err("a place names the resource it shows".into());
    }
    let resolved =
        shows(resource, view).ok_or_else(|| format!("nothing published is `{resource}`"))?;
    let Some(tab) = group_holding(tree, place)
        .and_then(|held| held.tabs.iter_mut().find(|tab| tab.id == place))
    else {
        return Err("that place is not in the layout".into());
    };
    let view = resolved.view;
    // The window the place is shows the resource from now on: its app, the record `Place` writes
    // for it (`LayoutDocument::resource_action`'s `shows`), and the view it shows it through. Everything
    // else the place keeps — its id, its strip, its place on the canvas, whether it is pinned.
    let window = Tab {
        id: place,
        title: resolved.title,
        tile: TileContent::LocalApp {
            app_id: resolved.app,
            label: resolved.label,
            note: String::new(),
        },
        app_title: None,
        view,
        pinned: tab.pinned,
    };
    let changed = tab.title != window.title || tab.view != window.view || tab.tile != window.tile;
    tab.title = window.title;
    tab.tile = window.tile;
    tab.view = window.view;
    tab.app_title = None;
    Ok(changed)
}

/// Float the place `group` at `float` , when the place asked to float at all.
fn float_new(workspace: &mut crate::Workspace, group: GroupId, float: Option<FloatPlace>) {
    if let Some(float) = float {
        workspace.layout.set_float(group, Some(float));
    }
}

/// Take `window` into the group `group` already on the workspace's layout, as its tab in front: a
/// place of this workspace's, whichever row it stands in.
fn join_strip(
    workspace: &mut crate::Workspace,
    row: usize,
    group: GroupId,
    window: Tab,
    taken: &str,
) -> Result<(), String> {
    let Some(strip) = workspace.strips.get_mut(row) else {
        return Err(taken.to_owned());
    };
    let Some(held) = strip.window_groups.iter_mut().find(|held| held.id == group) else {
        return Err(taken.to_owned());
    };
    let id = window.id;
    held.tabs.push(window);
    held.activate_tab(id);
    Ok(())
}

/// A canvas coordinate as a place keeps it.
pub fn clamp_coord(value: i64) -> i32 {
    i32::try_from(value).unwrap_or(if value < 0 { i32::MIN } else { i32::MAX })
}

/// A canvas side, at least one pixel.
pub fn clamp_side(value: i64) -> u32 {
    u32::try_from(value.max(1)).unwrap_or(u32::MAX)
}

/// The id space's counter mask, for an id this build derives rather than mints.
const PEER_MASK: u64 = crate::PEER_ID_COUNTER_MASK;
