//! What only this device has, as it answers another of the person's devices
//! ([`tilo_action_services::device_offers`]): the programs installed here that are no Tilo app,
//! which it opens for them in a window shared with their workspace, and the actions this session
//! offers on the device's own hardware, which it runs as well, at their own addresses under this
//! provider, as the session runs them for the person here.
//!
//! The device's dispatch decides who reads it: the person here, or the person on another of their
//! devices through an app this device's workspace lets drive it. This only answers.

use std::sync::Arc;

use tilo_action_services::device_offers::{DeviceOffers, Program, ProgramCall};
use tilo_actions::remote::{Admits as _, InvokeArgument};
use tilo_broker_core::services::LauncherServices as _;

/// The offers of the device this session runs on: the programs its desktop entries name, in
/// the person's language, the hardware actions among the session's own, and its programs opened
/// and closed through the session's window shares ([`crate::window_share`]), where the window
/// a program shows is shared with the caller's workspace.
pub(crate) fn session(
    actions: Option<Arc<crate::session_actions::SessionActions>>,
    launches: Arc<crate::launches::Launches>,
) -> Arc<DeviceOffers> {
    let (running, opening, stopping) = (actions.clone(), actions.clone(), actions.clone());
    Arc::new(DeviceOffers {
        programs: Box::new(installed),
        tilo_app: Box::new(move |id| {
            launches
                .applications()
                .iter()
                .any(|app| app.package_id == id && !app.unconfined)
        }),
        actions: Box::new(move || {
            actions
                .as_ref()
                .map(|actions| actions.offered())
                .unwrap_or_default()
        }),
        runs: Box::new(move |caller, request, admitted| {
            running
                .as_ref()
                .ok_or_else(|| "this session runs none of its own actions".to_owned())?
                .start(caller, request, admitted)
        }),
        runs_program: Box::new(move |caller, call, request, admitted| {
            let (action, arguments) = match call {
                ProgramCall::Open { program, workspace } => (
                    crate::window_share::OPEN_PROGRAM,
                    serde_json::json!({ "program": program, "workspace": workspace }),
                ),
                ProgramCall::Close { window } => (
                    crate::window_share::CLOSE_OPENED,
                    serde_json::json!({ "tab": window }),
                ),
            };
            let mut asked = request.clone();
            asked.target.address =
                tilo_actions::ActionAddress::new(crate::window_share::SHARES_RESOURCE, action);
            asked.argument =
                InvokeArgument::Json(arguments.as_object().cloned().unwrap_or_default());
            opening
                .as_ref()
                .ok_or_else(|| "this session opens no programs for another device".to_owned())?
                .start(caller, &asked, admitted)
        }),
        stops: Box::new(move |caller, id| {
            stopping
                .as_ref()
                .is_some_and(|actions| actions.stop_call(caller, id))
        }),
    })
}

/// The programs installed on this device that are no Tilo app, by name, from its desktop entries
/// in the person's language.
pub(crate) fn installed() -> Vec<Program> {
    programs_of(desktop_entry::cache::cached_scan(&crate::app_names::entry_locales()).entries)
}

/// The programs `entries` launch, by name: an application a person opens, not a Tilo app, which
/// is the workspace's and opens on any device.
fn programs_of(entries: Vec<desktop_entry::DesktopEntry>) -> Vec<Program> {
    let mut programs: Vec<Program> = entries
        .into_iter()
        .filter(|entry| entry.entry_type == desktop_entry::EntryType::Application)
        .filter(|entry| !entry.id.starts_with("so.tilo."))
        .map(|entry| Program {
            id: entry.id,
            name: entry.name,
            about: entry.comment.unwrap_or_default(),
        })
        .collect();
    programs.sort_by_key(|program| program.name.to_lowercase());
    programs
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The entry a desktop file `id` of type `kind` named `name` is.
    fn entry(id: &str, name: &str, kind: &str) -> desktop_entry::DesktopEntry {
        let contents = format!("[Desktop Entry]\nType={kind}\nName={name}\nExec=true\nURL=x\n");
        desktop_entry::entry::parse(&contents, id, std::path::Path::new("/x.desktop"), &[])
            .expect("the entry parses")
    }

    /// A device offers its programs by name, never a Tilo app or a link.
    #[test]
    fn a_device_offers_its_programs_by_name() {
        let programs = programs_of(vec![
            entry("org.gimp.GIMP", "GIMP", "Application"),
            entry("so.tilo.notes", "Notes", "Application"),
            entry("site", "A site", "Link"),
            entry("org.blender.Blender", "blender", "Application"),
        ]);
        let names: Vec<&str> = programs.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["blender", "GIMP"]);
    }
}
