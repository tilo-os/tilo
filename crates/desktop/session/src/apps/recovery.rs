//! A daemon may restart while a Browser window and its document are
//! still running. Ask the new daemon to admit the original process, then
//! reconnect only the same windows still displaying the same local items.

use std::collections::BTreeSet;
use std::os::fd::OwnedFd;
use std::sync::{Arc, mpsc};

use tilo_app_launch::{Links, links::HostedProcess};
use tilo_desktop_model::{TabId, TileContent, WorkspaceId};

use super::Apps;
use crate::Launches;

#[cfg(target_os = "linux")]
mod memory;

#[derive(Default)]
pub(super) struct Recovery {
    generation: u64,
    waiting: Vec<HostedProcess>,
    admitting: BTreeSet<u32>,
    ready: Vec<Answer>,
    answers: Option<(mpsc::Sender<Answer>, mpsc::Receiver<Answer>)>,
    #[cfg(target_os = "linux")]
    memory: memory::Windows,
}

struct Answer {
    process: Arc<HostedProcess>,
    page: Option<Page>,
    service: Option<OwnedFd>,
    #[cfg(target_os = "linux")]
    registration: Option<Arc<memory::Window>>,
}

impl Recovery {
    fn pending(&self, pid: u32, generation: u64) -> bool {
        self.generation != generation
            || self.admitting.contains(&pid)
            || self
                .waiting
                .iter()
                .any(|process| process.launcher_pid == pid)
    }
}

#[derive(PartialEq, Eq)]
struct Page {
    instance: u64,
    tab: TabId,
    surface: u64,
    item: String,
}

impl Apps {
    /// Keep the old window available while its process is being checked.
    /// Once a decision is final, an ineligible process never takes a new
    /// window or prevents the person from starting a fresh one.
    #[cfg(target_os = "linux")]
    pub(super) fn prepare_window_route(
        &self,
        links: &Links,
        app: &str,
        workspace: &str,
    ) -> Result<(), String> {
        let Some(pid) = links.hosted_launcher(app, workspace) else {
            return Ok(());
        };
        let state = self.state.borrow();
        let Some(launches) = state
            .launches
            .as_ref()
            .filter(|l| l.decided_by_the_daemon())
        else {
            return Ok(());
        };
        let waiting = || tilo_session_core::desktop::i18n::t("window-awaiting-readmission");
        let generation = launches.linked_generation().ok_or_else(waiting)?;
        if launches.has_current_launch(pid) {
            return Ok(());
        }
        if app == tilo_app_id::apps::BROWSER && state.recovery.pending(pid, generation) {
            return Err(waiting());
        }
        drop(state);
        links.retire_hosted(app, workspace, pid);
        Ok(())
    }

    /// The launch history can outlive individual tabs. Only a currently
    /// mapped window can supply a page item, through its own connection.
    fn mapped_page(&self, process: &HostedProcess, instance: u64) -> Option<Page> {
        let workspace = WorkspaceId::parse(&process.workspace)?;
        let app = &process.app;
        let desktop = self.desktop.borrow().clone()?;
        desktop.with_policy(|policy| {
            let tab = policy.tab_of_instance(app, instance)?;
            let handle = policy.handle();
            if handle.withholds_share(tab, app) {
                return None;
            }
            let surface = handle.read(|tree| {
                let here = tree.workspaces.iter().find(|w| w.id() == workspace)?;
                let window = here.tabs().find(|t| t.id == tab)?;
                match &window.tile {
                    TileContent::Foreign { app_id, surface_id }
                        if app_id == app && *surface_id != 0 =>
                    {
                        Some(*surface_id)
                    }
                    _ => None,
                }
            })?;
            if policy.tab_of(surface) != Some(tab) {
                return None;
            }
            let address = policy.device_item(app, tab)?;
            let item = address.strip_prefix(&format!("tl:{app}:"))?;
            runtime_portal::process_link::page_item(item).then(|| Page {
                instance,
                tab,
                surface,
                item: item.to_owned(),
            })
        })
    }

    /// The session loop never waits for launch decisions. Each new link
    /// replaces the receiver, so a late answer cannot restart a window.
    pub(crate) fn follow_recovery(&self) {
        let (launches, links, generation, waiting, accepted) = {
            let mut state = self.state.borrow_mut();
            let (Some(launches), Some(links)) = (state.launches.clone(), state.links.clone())
            else {
                return;
            };
            let Some(generation) = launches.linked_generation() else {
                return;
            };
            if state.recovery.generation != generation {
                state.recovery = Recovery {
                    generation,
                    waiting: links.hosted_processes(tilo_app_id::apps::BROWSER),
                    answers: Some(mpsc::channel()),
                    #[cfg(target_os = "linux")]
                    memory: std::mem::take(&mut state.recovery.memory),
                    ..Recovery::default()
                };
                if let Some(Ok(processes)) = &state.processes {
                    state.moves = Self::follow_moves(processes.clone(), state.wake.clone());
                }
            }
            let waiting = std::mem::take(&mut state.recovery.waiting);
            let mut ready = std::mem::take(&mut state.recovery.ready);
            let Some((_, accepted)) = &state.recovery.answers else {
                return;
            };
            ready.extend(accepted.try_iter());
            (launches, links, generation, waiting, ready)
        };
        for answer in accepted {
            let pid = answer.process.launcher_pid;
            if answer.page.is_some() && self.awaited(&answer.process.workspace).is_some() {
                self.state.borrow_mut().recovery.ready.push(answer);
                continue;
            }
            self.state.borrow_mut().recovery.admitting.remove(&pid);
            self.reconnect(&launches, &links, generation, answer);
        }
        if !waiting.is_empty() {
            self.admit_pages(&launches, generation, waiting);
        }
    }

    fn reconnect(&self, launches: &Arc<Launches>, links: &Links, generation: u64, answer: Answer) {
        let Some(page) = answer.page else { return };
        let process = &answer.process;
        let valid = launches.linked_generation() == Some(generation)
            && launches.has_current_launch(process.launcher_pid)
            && self.mapped_page(process, page.instance).as_ref() == Some(&page);
        let response = if valid {
            links
                .resume_page(
                    process,
                    page.instance,
                    &page.item,
                    generation,
                    answer.service,
                )
                .inspect_err(
                    |error| tracing::warn!(%error, "the page could not reconnect to its host"),
                )
                .ok()
        } else {
            None
        };
        #[cfg(target_os = "linux")]
        if let Some(window) = answer.registration
            && let Some(runtime) = launches.link_runtime()
        {
            let launches = Arc::clone(launches);
            runtime.spawn(async move {
                window.finish(&launches, generation, response).await;
            });
        }
        #[cfg(not(target_os = "linux"))]
        drop(response);
    }

    fn admit_pages(&self, launches: &Arc<Launches>, generation: u64, waiting: Vec<HostedProcess>) {
        let Some(runtime) = launches.link_runtime() else {
            return;
        };
        let Some(tx) = self
            .state
            .borrow()
            .recovery
            .answers
            .as_ref()
            .map(|(tx, _)| tx.clone())
        else {
            return;
        };
        let wake = self.state.borrow().wake.clone();
        for process in waiting {
            if self.awaited(&process.workspace).is_some() {
                self.state.borrow_mut().recovery.waiting.push(process);
                continue;
            }
            let pages: Vec<_> = process
                .windows
                .iter()
                .filter_map(|&window| self.mapped_page(&process, window))
                .collect();
            if pages.is_empty() {
                continue;
            }
            self.state
                .borrow_mut()
                .recovery
                .admitting
                .insert(process.launcher_pid);
            let launches = Arc::clone(launches);
            let tx = tx.clone();
            let wake = wake.clone();
            #[cfg(target_os = "linux")]
            let mut retained = self
                .state
                .borrow()
                .recovery
                .memory
                .matching(&process, &pages);
            runtime.spawn(async move {
                let process = Arc::new(process);
                let send = |answer| {
                    if tx.send(answer).is_ok()
                        && let Some(wake) = &wake
                    {
                        wake();
                    }
                };
                let renewed = renew(&launches, generation, &process).await;
                let mut submitted = false;
                if let Ok(mut service) = renewed {
                    // As soon as a row is ready let that window check
                    // its engine. No page waits on the tabs behind it.
                    for page in pages {
                        if launches.linked_generation() != Some(generation) {
                            return;
                        }
                        #[cfg(target_os = "linux")]
                        let Some(window) = retained.remove(&page.instance) else {
                            tracing::warn!("the window lost its previous page registration");
                            continue;
                        };
                        #[cfg(target_os = "linux")]
                        if !window.register(&launches, generation, true).await {
                            continue;
                        }
                        send(Answer {
                            process: Arc::clone(&process),
                            page: Some(page),
                            service: service.take(),
                            #[cfg(target_os = "linux")]
                            registration: Some(window),
                        });
                        submitted = true;
                    }
                } else if let Err(reason) = renewed {
                    tracing::warn!(%reason, "the daemon did not readmit this window");
                }
                if !submitted {
                    send(Answer {
                        process,
                        page: None,
                        service: None,
                        #[cfg(target_os = "linux")]
                        registration: None,
                    });
                }
            });
        }
    }
}

/// The optional service is opened by the original launcher, with
/// its own process identity. No old input or call crosses this link.
async fn renew(
    launches: &Launches,
    generation: u64,
    process: &HostedProcess,
) -> Result<Option<OwnedFd>, String> {
    let pid = process.launcher_pid;
    let original = launches
        .recoverable_window(pid, &process.app, &process.workspace)
        .ok_or("the original window is no longer available")?;
    let control = launches
        .readopt_window(generation, pid, &process.app, &process.workspace, original)
        .await?;
    #[cfg(target_os = "linux")]
    if let Some(control) = control {
        if let Ok(Ok(connection)) = tokio::task::spawn_blocking(move || {
            launcher::run::tilolang_window::renew_page_connection(&control)
        })
        .await
        {
            return Ok(Some(connection));
        }
        tracing::warn!("the retained page could not reconnect to Passwords");
    }
    #[cfg(not(target_os = "linux"))]
    drop(control);
    Ok(None)
}
