//! A physical click checked against the client's drawn controls. Shell test ids describe
//! layout as well as controls. Only the compositor knows whether a shell surface takes the point.

use super::{
    BUTTON_LEFT, BUTTON_RIGHT, Compositor, InputEvent, Json, Session, button, json, number,
    refusal, state, tap, target_fields,
};
use tilo_session_core::desktop::navigation::active_route;
use ui::window_targets::TargetAction;

struct Drawn {
    window: u64,
    targets: Vec<Json>,
    stamp: String,
    current: bool,
}

fn drawn(
    client: &Json,
    compositor: &Compositor,
    session: &Session<'_>,
) -> Result<Drawn, &'static str> {
    let tab = client["tab"].as_u64().ok_or("missing_tab")?;
    let window = client["window"].as_u64().ok_or("missing_window")?;
    let app = client["app_id"].as_str().ok_or("missing_app")?;
    // The shell transfers input to a menu as soon as it opens. The pointer hit test
    // can still see the previous frame until the surface has drawn.
    if crate::shell::keyboard_target_in(session.handle, session.overlays, session.shell.is_some())
        .part()
        .is_some()
    {
        return Err("overlay_active");
    }
    if session.locked.yes()
        || session.overview.get()
        || compositor.locked()
        || !compositor.keyboard_client()
        || compositor.surface_takes_keys()
    {
        return Err("input_captured");
    }
    let route = session
        .handle
        .read(|tree| {
            let route = active_route(tree)?;
            let mut matching = tree.tabs().filter(|t| t.id == tab);
            let tile = &matching.next()?.tile;
            (matching.next().is_none()
                && route.tab == tab
                && !app.is_empty()
                && client["workspace"] == route.workspace.to_string()
                && state::window_of_tile(tile) == Some(window)
                && state::tile_kind(tile).1 == app)
                .then_some(route)
        })
        .ok_or("inactive_client")?;
    if session.desktop.tab_of(window) != Some(tab)
        || compositor
            .focused_window()
            .is_none_or(|focus| focus.id != window)
    {
        return Err("window_not_focused");
    }
    let (x, y, w, h) = compositor.window_rect(window).ok_or("window_gone")?;
    let surface = compositor.window_shown(window);
    if client["geometry"] != json!([x, y, w, h])
        || surface.pointer("/buffer/attached") != Some(&Json::Bool(true))
        || surface.pointer("/buffer/size") != Some(&json!([w, h]))
        || surface.get("window_geometry") != Some(&json!([0, 0, w, h]))
        || surface.get("clip") != Some(&Json::Null)
        || surface.get("covered_by") != Some(&json!([]))
        || surface.get("pictured") != Some(&json!([]))
        || surface.get("effect")
            != Some(&json!({"offset": [0.0, 0.0], "scale": 1.0, "opacity": 1.0}))
    {
        return Err("client_not_visible");
    }
    // The policy keeps the last client placement relative to the desktop. As in
    // ShellDesktop::window_controls, restore the desktop origin for physical input.
    let (ox, oy) = session.desktop.origin();
    let origin = (f64::from(x) - f64::from(ox), f64::from(y) - f64::from(oy));
    let frame = session.handle.client_controls(tab, origin)?;
    let targets: Vec<_> = frame
        .controls
        .into_iter()
        .map(|(role, actions, control)| {
            let mut row = target_fields(&control.moved(f64::from(ox), f64::from(oy)));
            row.insert("role".into(), role.into());
            row.insert("actions".into(), json!(actions));
            Json::Object(row)
        })
        .collect();
    // Bind the entire decision, including warning labels and siblings, to the same owner.
    // Repainting identical content alone does not invalidate a stationary target.
    let bytes = serde_json::to_vec(&(
        route.strip.0,
        route.group,
        client,
        frame.connection,
        &targets,
    ))
    .map_err(|_| "invalid_targets")?;
    let stamp = blake3::hash(&bytes).to_hex().to_string();
    Ok(Drawn {
        window,
        targets,
        stamp,
        current: frame.current,
    })
}

pub(super) fn listing(request: &Json, compositor: &Compositor, session: &Session<'_>) -> Json {
    match drawn(&request["client"], compositor, session) {
        Ok(frame) => json!({"targets": frame.targets, "stamp": frame.stamp}),
        Err(code) => refusal(code, "the requested window has no current client listing"),
    }
}

/// The index belongs to the complete, unchanged listing. Several rows can share an action.
fn reaches(target: &Json, x: f64, y: f64, button: u32) -> bool {
    let contains = |field: &str| {
        let rect = &target[field];
        let (Some(left), Some(top), Some(width), Some(height)) = (
            rect[0].as_f64(),
            rect[1].as_f64(),
            rect[2].as_f64(),
            rect[3].as_f64(),
        ) else {
            return false;
        };
        x >= left && x < left + width && y >= top && y < top + height
    };
    let action = match button {
        BUTTON_LEFT => TargetAction::Activate,
        BUTTON_RIGHT => TargetAction::ShowContextMenu,
        _ => return false,
    };
    target["actions"]
        .as_array()
        .is_some_and(|offered| offered.contains(&json!(action)))
        && contains("rect")
        && contains("shown")
}

/// A distinct development op keeps an older session from ignoring a guard on `click_at`.
pub(super) fn click(request: &Json, compositor: &mut Compositor, session: &Session<'_>) -> Json {
    let (Some(x), Some(y)) = (number(request, "x"), number(request, "y")) else {
        return refusal("parse_error", "a window click takes a point");
    };
    if request.get("button").is_some_and(|b| !b.is_string()) {
        return refusal("parse_error", "a window click takes a named button");
    }
    let button = match button(request, "button") {
        Ok(button) => button,
        Err(error) => return error,
    };
    let frame = match drawn(&request["client"], compositor, session) {
        Ok(frame) if !frame.current => {
            return refusal(
                "client_pending",
                "the client has yet to draw a changed tree",
            );
        }
        Ok(frame) if request["stamp"] == frame.stamp => frame,
        Ok(_) => return refusal("client_changed", "the reviewed controls changed"),
        Err(code) => return refusal(code, "the window is no longer available"),
    };
    if !request["target"]
        .as_u64()
        .and_then(|i| usize::try_from(i).ok())
        .and_then(|i| frame.targets.get(i))
        .is_some_and(|target| reaches(target, x, y, button))
    {
        return refusal(
            "target_missed",
            "the visible control does not take this press here",
        );
    }
    if let Err(error) = compositor.input(InputEvent::PointerMotion { x, y }) {
        return refusal("input_failed", &error.to_string());
    }
    if let Err(code) = compositor.check_window_pointer(frame.window, (x, y)) {
        return refusal(code, "the pointer does not reach the reviewed client");
    }
    tap(compositor, button)
}
