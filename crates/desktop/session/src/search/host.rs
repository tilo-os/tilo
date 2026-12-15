//! What search reads of the session, fed every pass: who is here, the workspaces and the tabs they
//! show, where each window was, and the history the person typed and kept. Search is the session's
//! own, so this is the one place that hands it what only the host knows.

use std::rc::Rc;

use crate::Shared;
use crate::search;
use tilo_desktop_search::providers::places::Place;
use tilo_session_core::layout::tab_app;

impl Shared {
    /// Hand search what the session publishes when it changed: read after a frame, as the shell
    /// cannot read its own tree while it opens search.
    pub(crate) fn observe(&self) {
        // Who is here changes faster than what is published: people and
        // calls come and go between two API revisions, so the empty
        // palette's first group is not read with them. Reading it costs more
        // than the rest of this pass and a drag runs sixty of them, so it is
        // read when presence moved — everyone's face, the call they are in,
        // the window they switched to — and otherwise once a second, for what
        // it says from the clock alone: who is away, and who counts as an
        // agent.
        let people = self.sync.as_ref().map_or(0, |sync| sync.people_revision());
        let second = tilo_process_services::time::unix_now();
        if self.here_at.get() != second || self.here_seen.get() != people {
            self.here_at.set(second);
            self.here_seen.set(people);
            self.search.set_here(self.here_now());
        }
        // The workspaces as this frame shows them, before the API revision decides whether the
        // rest is worth reading again: a record held by another workspace is offered under that
        // workspace's name.
        self.search.set_workspaces(self.handle.read(|tree| {
            tree.workspaces
                .iter()
                .map(|held| (held.id().to_string(), held.name.clone()))
                .collect()
        }));
        // A held pointer drags or resizes a window, and every frame of it moves the shell — a change
        // of how the shell shows a window, not of what search offers, and the palette cannot open
        // while the pointer is held. The revision this read last is left as it was, so the survey
        // reads the shell once, in the first pass after the person lets go.
        if self.underway.get().gesture {
            return;
        }
        let now = self.published.revision();
        if *self.observed.borrow() == now {
            // The link can come back without anything on screen changing.
            self.keep_history();
            return;
        }
        self.observed.replace(now);
        let tabs = self.handle.read(|tree| {
            let mut tabs = Vec::new();
            for workspace in &tree.workspaces {
                let workspace_id = workspace.id().to_string();
                for tab in workspace
                    .strips
                    .iter()
                    .flat_map(|strip| &strip.window_groups)
                    .flat_map(|group| &group.tabs)
                {
                    tabs.push((
                        tab.id,
                        workspace_id.clone(),
                        tab_app(&tab.tile),
                        tab.title.clone(),
                    ));
                }
            }
            tabs
        });
        self.record_places(&tabs);
        let open_tabs = tabs.iter().map(|(tab, ..)| *tab).collect();
        // The downloaded programs, as their registry publishes them: search lists them from the one
        // registry the app sheets read too, so a registry that does not read back is said once, in
        // one place.
        let downloaded = self.downloaded_apps();
        let resources = self.published.resources();
        // What this device's readings list — its containers, drives, printers, processes and
        // journal records — so search finds an item whether or not the app showing it runs.
        self.search
            .set_device_rows(self.services.borrow().search_rows());
        // What a place made from a resource reads its app and views from: the same tree search and
        // the palette read.
        self.layout.borrow().targets().borrow_mut().take(&resources);
        // The notification centre's rows, as the session publishes them: the palette's empty field
        // lists what waits there, and search never reads a service's own resource.
        let waiting = resources
            .iter()
            .filter(|resource| {
                resource.id.as_str() == tilo_notifications_service::NOTIFICATIONS_RESOURCE
            })
            .flat_map(|resource| resource.children.clone())
            .collect();
        self.search
            .observe(&resources, open_tabs, downloaded, waiting);
        self.keep_history();
    }

    /// Where each app's window is now, for search's Continue: a window whose title changed since it
    /// was last seen was at a new place.
    pub(crate) fn record_places(&self, tabs: &[(u64, String, Option<String>, String)]) {
        let mut seen = self.places_seen.borrow_mut();
        seen.retain(|tab, _| tabs.iter().any(|(open, ..)| open == tab));
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_secs());
        for (tab, workspace_id, app, title) in tabs {
            let Some(app) = app else { continue };
            if title.trim().is_empty() || seen.get(tab) == Some(title) {
                continue;
            }
            seen.insert(*tab, title.clone());
            self.search.record_place(Place {
                app: app.clone(),
                workspace: workspace_id.clone(),
                tab: *tab,
                label: title.clone(),
                at: now,
                device: None,
            });
        }
    }

    /// Keep what changed of search's history in its settings section,
    /// through the setters of its fields; without a settings service it
    /// lasts as long as the session.
    pub(crate) fn keep_history(&self) {
        // Leave the latest choices and places in search while reconnecting. Once we hand a
        // setter to the service we never replay it, even if the connection breaks mid-write.
        if self.search.unkept.get() == (false, false)
            || self
                .link
                .as_ref()
                .is_some_and(|link| link.link_status() != runtime_collab::ShellLink::Linked)
        {
            return;
        }
        let history = search::history();
        for (setter, arguments) in self.search.take_unkept() {
            let kept = settings_sections::workspace::recording_history(
                crate::notices::settings_unanswered,
                || {
                    self.services
                        .borrow_mut()
                        .invoke(&history, &setter, &arguments)
                },
            );
            if let Some(Err(error)) = kept {
                tracing::warn!(%error, "search history not kept");
            }
        }
    }

    /// Host the desktop's search, with its kept history and what the session publishes.
    pub(crate) fn start_search(&self) {
        self.handle.set_search_host(
            Rc::clone(&self.search) as Rc<dyn tilo_session_core::desktop::state::SearchHost>
        );
        if let Some(kept) = self.services.borrow().read(&search::history()) {
            self.search.restore(&kept);
        }
        self.observe();
    }
}
