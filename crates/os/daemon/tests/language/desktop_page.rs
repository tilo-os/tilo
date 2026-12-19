//! The workspace's desktop in a browser: the windows its people have open on any device, read
//! from the workspace's shared layout and acted on there.
//!
//! The person's computer has Tasks open: its shell wrote the layout through the daemon, as a
//! session does. Their browser's desktop page is a view of the shell, run by the shell's own
//! process as any app's view is, and Tasks' window leads to the Tasks page: the window continues
//! on the web. Closing it on the page closes it on the layout through the layout's actions, which
//! the computer follows. The page's shell reads what a device's shell reads: the launcher lists
//! the apps the person may open, and opening one from it puts a window on the shared layout that
//! the computer shows. The person's agent's "show this" lands on the same layout, and the page
//! shows it.
//!
//! The styles the device's packages offer are one resource its daemon publishes in the person's
//! own workspace: the computer's shell and the page's menu follow it, a package installed while
//! they do is offered to both, and the person's own workspace decides who else reads it. The
//! style a person picks is the shell's own record there, changed by the shell's `show_style`
//! whoever calls it: the documents the computer's shell merges, and the page, show the pick.

#![cfg(target_os = "linux")]

use std::sync::Arc;
use std::time::Duration;

use runtime_collab::wire::shell::{ShellCall, ShellReply};
use serde_json::json;
use tilo_actions::remote::{Caller, Pending};
use tilo_desktop_model::ownership::{DESKTOP_APP, DESKTOP_DOCUMENT, DESKTOP_KIND};
use tilo_runtime::device::services::Daemon;
use tilo_server_protocol::page::{OpenedPage, PageAction, PageAddress, PagePatch, PageRefusal};
use tilo_user_identity::DeviceCert;
use tilo_workspace_service::app_serving::PageAct;

use crate::language::agent_fixture::act;
use crate::language::host;

const TASKS: &str = "so.tilo.tasks";
const NOTES: &str = "so.tilo.notes";
/// The Files app, installed here and openable by the person like any other.
const FILES: &str = "so.tilo.file-explorer";
const SHELL: &str = "so.tilo.shell";
/// The layout's provider and resource, whose actions place, read and close the windows of a
/// workspace on this computer.
const LAYOUT: (&str, &str) = ("tilo.layout", "workspace:layout");
const FRAMES: &str = "so.tilo.shell:frames";
const STRIPS: &str = "so.tilo.shell:strips";

/// A style package a person writes: a view of the layout and nothing else, its one line naming it.
const TIMELINE: &str = r#"app atest.timeline "A timeline"

use so.tilo.shell as shell

/// Timeline of the layout
view timeline(a: shell.Layout) {
    ui.Text("Timeline of {a.places.count()} places")
}
"#;

/// The person's own workspace: where the device's own resources are read, and the shell's record
/// is kept.
fn own_workspace(host: &host::Host) -> String {
    let root: [u8; 32] = hex::decode(host.person()).unwrap().try_into().unwrap();
    tilo_server_protocol::servers::person_workspace_id(&root)
}

/// The words a menu names the shell's own style `style` by: its doc line, as the one rule that
/// finds a package's styles reads it.
fn style_line(style: &str) -> String {
    tilolang_workspace::styles::installed(&[])
        .into_iter()
        .find(|offered| offered.style == style)
        .map_or_else(
            || panic!("the shell offers {style}"),
            |offered| offered.line,
        )
}

/// What `pending` settles to, within the bound a hung test is given.
async fn answered<T: Send + 'static>(pending: Pending<T>) -> T {
    tokio::task::spawn_blocking(move || {
        pending
            .wait_timeout(tilo_test_env::hang_bound())
            .ok()
            .flatten()
            .expect("the page answers")
    })
    .await
    .unwrap()
}

/// The person's browser, listed in `workspace` as a web sign-in lists the device it makes the
/// browser: a page's app runs as the device that reads it, so the workspace must know it.
async fn browser(host: &host::Host, workspace: &str) -> (Caller, DeviceCert) {
    let (key, cert) = host.browser_key();
    listed(host, workspace, (&key, &cert)).await;
    host::linked(&cert, workspace)
}

/// `cert`, a device the person's root certified, listed in `workspace` as a web sign-in lists the
/// browser it makes.
async fn listed(
    host: &host::Host,
    workspace: &str,
    (key, cert): (&ed25519_dalek::SigningKey, &DeviceCert),
) {
    host.daemon()
        .workspaces()
        .enter(workspace, (cert, key))
        .await
        .expect("the browser lists itself in the workspace");
}

/// The workspace's desktop page, opened by `reader` in that workspace, as the server opens it
/// for a browser that proved itself to them.
async fn open(
    daemon: &Arc<Daemon>,
    workspace: &str,
    reader: &(Caller, DeviceCert),
) -> Result<OpenedPage, PageRefusal> {
    open_at(daemon, workspace, reader, "desktop").await
}

/// The workspace's page of `app` (`""` for its front page), opened by `reader` as [`open`]
/// opens its desktop.
async fn open_at(
    daemon: &Arc<Daemon>,
    workspace: &str,
    (caller, cert): &(Caller, DeviceCert),
    app: &str,
) -> Result<OpenedPage, PageRefusal> {
    let pages = daemon
        .pages()
        .expect("the daemon serves its workspace's pages");
    let caller = caller.clone().in_workspace(workspace.to_owned());
    answered(pages.open(
        collab_types::WorkspaceId::parse(workspace).unwrap(),
        (&caller, cert),
        PageAddress {
            workspace: workspace.to_owned(),
            app: app.into(),
            show: None,
        },
    ))
    .await
}

/// One desktop page a test reads: what it showed whole, and what moved on it since.
struct Page {
    daemon: Arc<Daemon>,
    workspace: collab_types::WorkspaceId,
    opened: OpenedPage,
}

impl Page {
    async fn of(daemon: &Arc<Daemon>, workspace: &str, reader: &(Caller, DeviceCert)) -> Self {
        Self::at(daemon, workspace, reader, "desktop").await
    }

    /// The workspace's page of `app` (`""` for its front page), as [`Self::of`] opens its
    /// desktop.
    async fn at(
        daemon: &Arc<Daemon>,
        workspace: &str,
        reader: &(Caller, DeviceCert),
        app: &str,
    ) -> Self {
        let opened = open_at(daemon, workspace, reader, app)
            .await
            .unwrap_or_else(|refused| panic!("a member's page of {app:?} opens: {refused:?}"));
        Self {
            daemon: Arc::clone(daemon),
            workspace: collab_types::WorkspaceId::parse(workspace).unwrap(),
            opened,
        }
    }

    /// `act` on the page, or with none, what moved on it since: its patches as one piece.
    async fn act(&self, act: Option<(u32, PageAction)>) -> String {
        self.try_act(act).await.expect("the page is acted on")
    }

    /// [`Self::act`], or why the device refused the page.
    async fn try_act(&self, act: Option<(u32, PageAction)>) -> Result<String, PageRefusal> {
        self.acted(act.map(|(id, action)| PageAct {
            id,
            target: None,
            action,
            signed: None,
        }))
        .await
    }

    /// A press of element `id` of `shown`, signed by the browser `browser` as the page script
    /// signs it: with the call the element says it runs (its `data-c`), or `call` in its place.
    async fn press_signed(
        &self,
        host: &host::Host,
        browser: &(ed25519_dalek::SigningKey, DeviceCert),
        (shown, id): (&str, u32),
        call: Option<&str>,
    ) -> Result<String, PageRefusal> {
        let opening = format!("data-p=\"{id}\"");
        let element = &shown[shown
            .find(&opening)
            .unwrap_or_else(|| panic!("element {id} on the page: {shown}"))..];
        let element = &element[..element.find('>').unwrap()];
        let shows = element
            .split_once("data-c=\"")
            .and_then(|(_, rest)| rest.split_once('"'))
            .map(|(call, _)| call);
        let call = call
            .or(shows)
            .unwrap_or_else(|| panic!("element {id} says the call it runs: {element}"));
        let act = json!({"id": id, "target": null, "action": PageAction::Activate, "call": call});
        let signed = host.signs(browser, &self.opened.app, &act);
        self.acted(Some(PageAct {
            id,
            target: None,
            action: PageAction::Activate,
            signed: Some(Box::new(signed)),
        }))
        .await
    }

    /// The page whole as it stands now, in the light look.
    async fn whole(&self) -> String {
        let pages = self.daemon.pages().unwrap();
        answered(pages.appearance(self.workspace, self.opened.page, false))
            .await
            .expect("the page draws whole")
            .expect("the page shows a window")
            .body
    }

    /// `act` on the page: what moved on it, or why the device refused the page.
    async fn acted(&self, act: Option<PageAct>) -> Result<String, PageRefusal> {
        let pages = self.daemon.pages().unwrap();
        let patches = answered(pages.act(self.workspace, self.opened.page, act)).await?;
        Ok(patched(&patches))
    }

    /// The page as it moves, until `shows` is true of what it showed: the page whole first, then
    /// each change. What it showed then.
    async fn until(&self, what: &str, shows: impl Fn(&str) -> bool) -> String {
        if shows(&self.opened.body) {
            return self.opened.body.clone();
        }
        let last = std::sync::Mutex::new(String::new());
        let moving = async {
            loop {
                let moved = self.act(None).await;
                if shows(&moved) {
                    return moved;
                }
                if !moved.is_empty() {
                    *last.lock().unwrap() = moved;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        };
        // Given up on before the harness's own bound, so the failure says what the page showed.
        tilo_test_env::within(what, async {
            tokio::time::timeout(Duration::from_secs(120), moving)
                .await
                .unwrap_or_else(|_| {
                    panic!(
                        "{what}: the page showed {}\nand last moved {}",
                        self.opened.body,
                        last.lock().unwrap()
                    )
                })
        })
        .await
    }

    /// The page as it answers the press on the dock's launcher entry: the launcher open.
    async fn open_launcher(&self) -> String {
        // Pressed on the page as it stands now, drawn whole: the ids of what it first showed are
        // gone once the desktop drew over its place, or a sheet over the band.
        let whole = self.whole().await;
        let whole = if labelled(&whole, "Launcher").is_some() {
            whole
        } else {
            self.until("the dock's launcher entry", |html| {
                labelled(html, "Launcher").is_some()
            })
            .await
        };
        let launcher = labelled(&whole, "Launcher")
            .unwrap_or_else(|| panic!("the dock's launcher entry: {whole}"));
        let opened = self.act(Some((launcher, PageAction::Activate))).await;
        if opened.contains("data-w=\"Autocomplete\"") {
            opened
        } else {
            self.until("the launcher opens over the desktop", |html| {
                html.contains("data-w=\"Autocomplete\"")
            })
            .await
        }
    }

    fn close(&self) {
        self.daemon
            .pages()
            .unwrap()
            .close(self.workspace, self.opened.page);
    }
}

/// The window frames the shell's view writes, each from its opening tag to the next one's.
fn windows(html: &str) -> Vec<&str> {
    html.split("data-w=\"WindowFrame\"").skip(1).collect()
}

/// The patches the page answered with, as one piece of HTML.
fn patched(patches: &[PagePatch]) -> String {
    patches
        .iter()
        .filter_map(PagePatch::html)
        .collect::<Vec<_>>()
        .join("")
}

/// The number of the element named `label` in `html`: by its `aria-label`, or, for a control that
/// shows its words instead of a label of its own, by the words it shows. A reader hears the same
/// name either way, and a page's control is reached here as a person reaches it.
fn labelled(html: &str, label: &str) -> Option<u32> {
    labelled_named(html, label).or_else(|| {
        let at = html.rfind(&format!(">{label}<"))?;
        enclosing_id(html, at.saturating_add(1))
    })
}

/// The number of the control whose own words begin `words`: a control that shows the name a
/// reader hears rather than carrying it as an `aria-label`.
fn labelled_words(html: &str, words: &str) -> Option<u32> {
    let at = html.rfind(&format!(">{words}"))?;
    enclosing_id(html, at.saturating_add(1))
}

/// Where the launcher's apps stand in `html`, and the part of it they fill: the rows under its
/// "All apps" heading, up to the next heading (the windows'), each a row whose detail is the
/// app's id (`ui.Suggestion(label: name, subtitle: id)`). Neither the dock's tiles nor a window's
/// row are in it.
fn apps_section(html: &str) -> Option<(usize, &str)> {
    let start = html.find(">All apps</h3>")?;
    let rest = html.get(start..)?;
    let end = rest.get(1..)?.find("<h3").map_or(rest.len(), |at| at + 1);
    Some((start, rest.get(..end)?))
}

/// The number of the launcher's row for the app `id`.
fn listed_app(html: &str, id: &str) -> Option<u32> {
    let (start, section) = apps_section(html)?;
    let at = section.find(&format!("<span class=\"tilo-detail\">{id}<"))?;
    enclosing_id(html, start + at)
}

/// The apps a page's launcher lists, by their own ids: exactly the rows of the apps it may open.
fn launcher_apps(html: &str) -> Vec<String> {
    let Some((_, section)) = apps_section(html) else {
        return Vec::new();
    };
    let detail = "class=\"tilo-detail\">";
    let mut apps: Vec<String> = section
        .match_indices(detail)
        .filter_map(|(at, _)| {
            let rest = section.get(at + detail.len()..)?;
            rest.split('<').next().map(str::to_owned)
        })
        .collect();
    apps.sort();
    apps.dedup();
    apps
}

/// The number of the nearest numbered element around the text at `at`: the words stand in the
/// element that draws them, under the control or inside its row.
fn enclosing_id(html: &str, at: usize) -> Option<u32> {
    let mut rest = html.get(..at)?;
    while let Some(start) = rest.rfind('<') {
        let tag = rest.get(start..)?;
        let open = tag.get(..tag.find('>')?)?;
        if !open.starts_with("</")
            && let Some(id) = open
                .split("data-p=\"")
                .nth(1)
                .and_then(|rest| rest.split('"').next())
                .and_then(|number| number.parse().ok())
        {
            return Some(id);
        }
        rest = rest.get(..start)?;
    }
    None
}

/// The number of the shell's style menu on a page: the control that names the style the shell
/// shows. A wide bar draws it with its words, a compact one with an `aria-label` alone, and the
/// canvas style keeps it in the person's own menu — all the same control.
fn style_menu(html: &str) -> Option<u32> {
    let named = html
        .split("aria-label=\"")
        .skip(1)
        .filter_map(|rest| rest.split('"').next())
        .find(|label| label.starts_with("Showing ") || label.ends_with(": style and workspaces"));
    named
        .and_then(|label| labelled(html, label))
        .or_else(|| labelled_words(html, "Showing "))
        .or_else(|| labelled_words(html, "You: style and workspaces"))
}

/// The number of the innermost element whose `aria-label` is `label`.
fn labelled_named(html: &str, label: &str) -> Option<u32> {
    let at = html.rfind(&format!("aria-label=\"{label}\""))?;
    let open = html.get(html.get(..at)?.rfind('<')?..at)?;
    open.split("data-p=\"")
        .nth(1)?
        .split('"')
        .next()?
        .parse()
        .ok()
}

/// The number of the button labelled `label` in the window showing `words`.
fn button_in_window(html: &str, words: &str, label: &str) -> Option<u32> {
    let window = windows(html)
        .into_iter()
        .find(|window| window.contains(words))?;
    let at = window.find(&format!("aria-label=\"{label}\""))?;
    let open = window.get(window.get(..at)?.rfind("<button")?..)?;
    open.split('>')
        .next()?
        .split("data-p=\"")
        .nth(1)?
        .split('"')
        .next()?
        .parse()
        .ok()
}

/// The person's computer: the shell the daemon admits, which reads and writes the layout.
struct Computer {
    shell: runtime_collab::ShellClient,
    workspace: String,
    /// Where the shell's follow of the device's writes read up to.
    written: std::sync::Mutex<Option<runtime_collab::wire::shell::WritesCursor>>,
}

impl Computer {
    fn of(daemon: &Daemon, workspace: &str) -> Self {
        let link = daemon.shell_link().unwrap();
        link.set_nonblocking(true).unwrap();
        let (shell, _) = runtime_collab::ShellClient::open(
            tokio::net::UnixStream::from_std(link).unwrap(),
            tilo_action_calls::serve,
        );
        Self {
            shell,
            workspace: workspace.to_owned(),
            written: std::sync::Mutex::default(),
        }
    }

    /// The layout, as the computer reads it now.
    async fn layout(&self) -> Option<automerge::AutoCommit> {
        let bytes = self
            .document(&self.workspace, DESKTOP_APP, DESKTOP_DOCUMENT)
            .await?;
        Some(automerge::AutoCommit::load(&bytes).unwrap())
    }

    /// The styles the device offers as the computer's shell reads them in the person's own
    /// workspace `own`, with the revision they were read at: at once, or with `after`, once they
    /// moved past it (or as they stand when the read's wait ends).
    async fn styles(
        &self,
        own: &str,
        after: Option<String>,
    ) -> (Option<String>, tilo_workspace_service::styles::StyleList) {
        use tilo_actions::remote::{ReadAnswer, RemoteActionMessage, ResourceReadRequest};
        let wait_ms = after.is_some().then_some(5_000);
        let message = RemoteActionMessage::ResourceRead {
            correlation: 0,
            on_behalf_of: None,
            read: ResourceReadRequest {
                workspace: own.to_owned(),
                app: tilo_workspace_service::styles::STYLES_APP.to_owned(),
                record: String::new(),
                joined: false,
                after,
                wait_ms,
                answer: ReadAnswer::Reading,
            },
        };
        let reply = self.shell.act(None, message).await.unwrap();
        let frame = reply;
        let RemoteActionMessage::ResourceReading {
            result: Ok(readings),
            ..
        } = frame
        else {
            panic!("the person's shell reads the device's styles");
        };
        let readings: serde_json::Value = serde_json::from_str(&readings).unwrap();
        let revision = readings["revision"].as_str().map(str::to_owned);
        let styles = serde_json::from_value(readings["records"][0]["value"].clone())
            .expect("the styles read as their list");
        (revision, styles)
    }

    /// The documents of `app` in `workspace` the device took a write to since the computer last
    /// asked, as the computer's shell is told of them to merge them.
    async fn writes(&self, workspace: &str, app: &str) -> Vec<String> {
        let after = *self.written.lock().unwrap();
        match self.shell.call(ShellCall::Writes { after }).await.unwrap() {
            ShellReply::Writes(runtime_collab::wire::shell::WritesPage {
                writes: Some(written),
                cursor,
            }) => {
                *self.written.lock().unwrap() = Some(cursor);
                written
                    .into_iter()
                    .filter(|written| written.workspace == workspace && written.app == app)
                    .map(|written| written.record)
                    .collect()
            }
            other => panic!("the daemon tells the shell what it wrote: {other:?}"),
        }
    }

    /// `app`'s document `document` of `workspace`, whole, as the computer's shell reads it to
    /// merge it.
    async fn document(&self, workspace: &str, app: &str, document: &str) -> Option<Vec<u8>> {
        shell_document(&self.shell, workspace, app, document).await
    }

    /// Wait until a document of the shell the device wrote in `own` has `style` as the style
    /// shown: the name it has there, which is the name the computer's shell merges it under.
    async fn picked(&self, own: &str, style: &str) -> String {
        tilo_test_env::within("the pick reaches the documents the shell merges", async {
            loop {
                for document in self.writes(own, SHELL).await {
                    let shows = self
                        .document(own, SHELL, &document)
                        .await
                        .is_some_and(|bytes| shows_style(&document, bytes, style));
                    if shows {
                        return document;
                    }
                }
            }
        })
        .await
    }

    /// The apps the layout's windows run.
    async fn window_apps(&self) -> Vec<String> {
        self.layout()
            .await
            .and_then(|layout| tilo_desktop_model::shared_resource::read(&layout, None))
            .iter()
            .flat_map(|layout| layout.tree.tabs())
            .filter_map(|tab| match &tab.tile {
                tilo_desktop_model::TileContent::LocalApp { app_id, .. } => Some(app_id.clone()),
                _ => None,
            })
            .collect()
    }

    /// The window the layout runs `app` in, by its key on the layout.
    async fn window_of(&self, app: &str) -> Option<u64> {
        let layout = self.layout().await?;
        let desktop = tilo_desktop_model::shared_resource::read(&layout, None)?;
        desktop.tree.tabs().find_map(|tab| {
            matches!(&tab.tile, tilo_desktop_model::TileContent::LocalApp { app_id, .. } if app_id == app)
                .then_some(tab.id)
        })
    }

    /// The tab in front in `person`'s view of the computer's layout, which the layout's own
    /// activate writes: what is in front is theirs, so the workspace's shared layout never holds
    /// it.
    async fn front(&self, person: &str) -> Option<u64> {
        let record = tilo_desktop_model::person_view::resource_of(person);
        let bytes = self.document(&self.workspace, DESKTOP_APP, &record).await?;
        let doc = automerge::AutoCommit::load(&bytes).ok()?;
        let view = tilo_desktop_model::person_view::PersonView::read(&doc);
        let strip = view.front_strip?;
        let group = *view.front_group.get(&strip)?;
        view.front_tab.get(&group).copied()
    }

    /// Where the window `tab` stands on the canvas, as the computer reads the layout: what a
    /// drag and a resize on the page committed.
    async fn arranged(&self, tab: u64) -> Option<tilo_desktop_model::CanvasPlace> {
        let layout = self.layout().await?;
        let desktop = tilo_desktop_model::shared_resource::read(&layout, None)?;
        desktop.tree.workspaces.iter().find_map(|workspace| {
            workspace
                .strips
                .iter()
                .flat_map(|strip| &strip.window_groups)
                .find(|group| group.tabs.iter().any(|shown| shown.id == tab))
                .and_then(|group| workspace.layout.place_of(group.id))
        })
    }

    /// Write the layout with `app` open in one window, as the person's session first writes it.
    async fn open_first(&self, person: &str, (app, title): (&str, &str)) {
        use tilo_desktop_model::{Layout, Strip, StripId, Workspace, WorkspaceId};
        let id = WorkspaceId::parse(&self.workspace).unwrap();
        let mut shown = Workspace::new(id, "Workspace");
        shown.strips = vec![Strip::new(StripId(10), "Main")];
        let tree = Layout {
            active: id,
            workspaces: vec![shown],
            ..Layout::default()
        };
        let mut layout =
            tilo_desktop_model::record::founded(&self.workspace).expect("the layout founds");
        tilo_desktop_model::desktop_doc::write_shared(
            &mut layout,
            &tree,
            &[],
            &[],
            &std::collections::BTreeMap::default(),
        );
        layout.commit_with(
            automerge::transaction::CommitOptions::default().with_message(
                tilo_desktop_model::shared_resource::housekeeping_message(person, &layout),
            ),
        );
        let none = |_: &str, _: &str| None;
        // The computer's own layout: what it shows in front is its own, never the daemon's.
        let change = tilo_desktop_model::layout::apply_to_document(
            &layout,
            &automerge::AutoCommit::new(),
            &tilo_desktop_model::layout::LayoutAction::OpenWindow {
                app: app.to_owned(),
                title: title.to_owned(),
                record: String::new(),
                opened_by: None,
            },
            &tilo_desktop_model::layout::Applying {
                by_the_person: true,
                author: person,
                shows: &none,
                records: &[],
            },
            1_763_000_000,
        )
        .unwrap()
        .layout
        .expect("the window is added");
        tilo_automerge::ApplyIncoming::load_incoming(&mut layout, &change).unwrap();
        tilo_test_env::within("the daemon takes the computer's layout", async {
            loop {
                let written = self
                    .shell
                    .call(ShellCall::Write {
                        workspace: self.workspace.clone(),
                        app: DESKTOP_APP.to_owned(),
                        kind: Some(DESKTOP_KIND.to_owned()),
                        record: DESKTOP_DOCUMENT.to_owned(),
                        changes: layout.save(),
                    })
                    .await
                    .unwrap();
                match written {
                    ShellReply::Written(Ok(())) => return,
                    ShellReply::Written(Err(refusal)) if refusal.contains("Waiting") => {
                        tokio::time::sleep(Duration::from_millis(50)).await;
                    }
                    other => panic!("the daemon takes the computer's layout: {other:?}"),
                }
            }
        })
        .await;
    }

    /// Wait until the computer's layout runs the windows `apps`.
    async fn shows(&self, apps: &[&str]) {
        let last = std::sync::Mutex::new(None);
        let following = async {
            loop {
                let held = self.window_apps().await;
                if held == apps {
                    return;
                }
                *last.lock().unwrap() = Some(held);
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        };
        // Given up on before the harness's own bound, so the failure says what the layout held.
        tilo_test_env::within("the computer follows the layout", async {
            tokio::time::timeout(Duration::from_secs(120), following)
                .await
                .unwrap_or_else(|_| {
                    panic!(
                        "the computer's layout runs {:?}, not {apps:?}",
                        last.lock().unwrap()
                    )
                });
        })
        .await;
    }
}

#[test]
fn a_window_open_on_a_computer_is_on_the_desktop_page_and_closes_from_there() {
    host::run_with(&["shell", "tasks"], |host| async move {
        let (daemon, workspace) = (host.daemon(), host.workspace().to_owned());

        // Her computer has Tasks open.
        let computer = Computer::of(&daemon, &workspace);
        computer.open_first(host.person(), (TASKS, "Tasks")).await;

        // Her browser opens the workspace's desktop: the shell's window frame for Tasks is there,
        // and its well shows Tasks' own page. The page is the shell's view written by its
        // widgets, not markup of the device's own.
        let caller = browser(&host, &workspace).await;
        let page = Page::of(&daemon, &workspace, &caller).await;
        let tasks_page = format!("src=\"/w/{workspace}/tasks");
        let shown = page
            .until(
                "the window is on the page, its own page in the well",
                |html| {
                    windows(html)
                        .iter()
                        .any(|window| window.contains("data-well=") && window.contains(&tasks_page))
                },
            )
            .await;
        assert!(
            !page.opened.body.contains("tilo-home"),
            "no markup of the device's own: {}",
            page.opened.body
        );

        // She closes it on the page: her computer's layout loses it.
        let close = button_in_window(&shown, "Tasks", "Close")
            .unwrap_or_else(|| panic!("the window's Close button: {shown}"));
        page.act(Some((close, PageAction::Activate))).await;
        computer.shows(&[]).await;

        // The dock's launcher opens on the page, as it does on a device: the panel lists the apps
        // she may open.
        // The dock stands again once no window covers it.
        let whole = page
            .until("the dock's launcher entry", |html| {
                labelled(html, "Launcher").is_some()
            })
            .await;
        let launcher = labelled(&whole, "Launcher").unwrap();
        let listed = page.act(Some((launcher, PageAction::Activate))).await;
        let listed = if listed_app(&listed, TASKS).is_some() {
            listed
        } else {
            page.until("the launcher lists Tasks", |html| {
                listed_app(html, TASKS).is_some()
            })
            .await
        };
        let tasks_row = listed_app(&listed, TASKS)
            .unwrap_or_else(|| panic!("the launcher's row for Tasks, by its app id: {listed}"));

        // She opens Tasks from the launcher: it stands on the shared layout as a window, her
        // computer shows it, and so does the page.
        page.act(Some((tasks_row, PageAction::Activate))).await;
        computer.shows(&[TASKS]).await;
        page.until("the page shows the window it opened", |html| {
            html.contains(&tasks_page)
        })
        .await;
        page.close();
    });
}

/// A person's act on an app's page, signed by her browser for the app the page names, is carried
/// out as hers: New note on Notes' page makes a note, as the browser's page signs it.
#[test]
fn a_signed_act_on_an_apps_page_makes_what_it_asks() {
    host::run_with(&["notes"], |host| async move {
        let (daemon, workspace) = (host.daemon(), host.workspace().to_owned());
        let (key, cert) = host.certify(
            "Ada's browser",
            tilo_user_identity::DeviceCapabilities::member(),
        );
        listed(&host, &workspace, (&key, &cert)).await;
        let caller =
            tilo_workspace_service::service::local_caller(&cert).in_workspace(workspace.clone());
        let page = Page::at(&daemon, &workspace, &(caller, cert.clone()), "notes").await;
        assert_eq!(
            page.opened.app, "so.tilo.notes",
            "the page names the app its acts are signed for by its id"
        );
        let shown = page
            .until("New note on Notes' page", |html| {
                labelled(html, "New note").is_some()
            })
            .await;
        let id = labelled(&shown, "New note").unwrap();
        // The page sends the element's target (its `data-t`) with what was done on it.
        let opening = format!("data-p=\"{id}\"");
        let element = &shown[shown.find(&opening).unwrap()..];
        let element = &element[..element.find('>').unwrap()];
        let target = element
            .split_once("data-t=\"")
            .and_then(|(_, rest)| rest.split_once('"'))
            .map(|(target, _)| target.to_owned());

        let asked = json!({"id": id, "target": target, "action": PageAction::Activate});
        let mut request = host::call(
            &page.opened.app,
            tilo_actions::ActionAddress::new(&page.opened.app, "act"),
            &asked,
        );
        request.signed = Some(Box::new(
            tilo_server_protocol::invocation::sign_invocation_now(
                &workspace,
                &request,
                &cert,
                &key,
                tilo_clock::unix_now_ns(),
            )
            .unwrap(),
        ));
        let pages = daemon.pages().unwrap();
        let acted = answered(pages.act(
            page.workspace,
            page.opened.page,
            Some(PageAct {
                id,
                target,
                action: PageAction::Activate,
                signed: tilo_actions::remote::SignedCall::of(&request).map(Box::new),
            }),
        ))
        .await
        .unwrap_or_else(|refused| panic!("the signed act is taken: {refused:?}"));
        if !patched(&acted).contains("<textarea") {
            page.until("the new note's title to type in", |html| {
                html.contains("<textarea")
            })
            .await;
        }
    });
}

/// An empty notebook's page says what starts the first note and offers New note there: pressing
/// it makes the note in the open notebook, as the bar's New note does, and its title takes the
/// caret.
#[test]
fn the_empty_notebooks_own_new_note_makes_the_first_note() {
    host::run_with(&["notes"], |host| async move {
        let (daemon, workspace) = (host.daemon(), host.workspace().to_owned());
        let page = Page::at(
            &daemon,
            &workspace,
            &browser(&host, &workspace).await,
            "notes",
        )
        .await;
        let shown = page
            .until("the empty notebook's state on Notes' page", |html| {
                html.contains("Start your first note")
            })
            .await;
        let state = shown.find("Start your first note").unwrap();
        let after = &shown[state..];
        let control = after
            .find("data-a=\"activate\"")
            .unwrap_or_else(|| panic!("the state offers an action: {shown}"));
        let open = &after[after[..control].rfind('<').unwrap()..control];
        let id: u32 = open
            .split("data-p=\"")
            .nth(1)
            .and_then(|rest| rest.split('"').next())
            .and_then(|number| number.parse().ok())
            .unwrap_or_else(|| panic!("the state's action is numbered: {open}"));
        let mut acted = page.act(Some((id, PageAction::Activate))).await;
        if !acted.contains("<textarea") {
            acted = page
                .until("the new note's title to type in", |html| {
                    html.contains("<textarea")
                })
                .await;
        }
        // The title she types there is the workspace's: the notebook's tree lists the note by it.
        let field = &acted[acted.find("<textarea").unwrap()..];
        let field: u32 = field[..field.find('>').unwrap()]
            .split("data-p=\"")
            .nth(1)
            .and_then(|rest| rest.split('"').next())
            .and_then(|number| number.parse().ok())
            .unwrap_or_else(|| panic!("the title field is numbered: {acted}"));
        let title = "Booted from the page";
        page.act(Some((field, PageAction::Value(title.to_owned()))))
            .await;
        page.until("the tree listing the note by its title", |html| {
            html.match_indices(title).any(|(at, _)| {
                let tag = &html[html[..at].rfind('<').unwrap_or(0)..at];
                !tag.starts_with("<textarea")
            })
        })
        .await;
        // A smaller browser window still lists the note beside it, by the name a reader hears.
        let resized = page
            .act(Some((
                0,
                PageAction::Resize {
                    width: 1024,
                    height: 640,
                },
            )))
            .await;
        assert!(
            resized.contains(&format!("role=\"treeitem\" aria-label=\"{title}\"")),
            "the tree lists the note at 1024 pixels: {resized}"
        );
    });
}

/// The workspace's front page is its shell view directly: the window open on her
/// computer stands there with its own page in its well, and closes from there.
#[test]
fn the_front_page_carries_the_workspaces_desktop() {
    host::run_with(&["shell", "tasks"], |host| async move {
        let (daemon, workspace) = (host.daemon(), host.workspace().to_owned());
        let computer = Computer::of(&daemon, &workspace);
        computer.open_first(host.person(), (TASKS, "Tasks")).await;

        let page = Page::at(&daemon, &workspace, &browser(&host, &workspace).await, "").await;
        assert!(
            !page.opened.body.contains("tilo-home"),
            "no hand-coded front-page wrapper: {}",
            page.opened.body
        );
        let tasks_page = format!("src=\"/w/{workspace}/tasks");
        let shown = page
            .until("Tasks' window on the front page's desktop", |html| {
                windows(html)
                    .iter()
                    .any(|window| window.contains("data-well=") && window.contains(&tasks_page))
            })
            .await;
        // A single focused window can put its controls in the shell's shared top bar.
        // Only press Close when it is unambiguous which window the bar controls.
        let frames = windows(&shown);
        assert_eq!(frames.len(), 1);
        assert!(frames[0].contains("Tasks"));
        let mut buttons = shown
            .split("<button ")
            .skip(1)
            .filter_map(|tag| tag.split_once('>'))
            .map(|(open, _)| open)
            .filter(|open| open.contains("aria-label=\"Close\""));
        let button = buttons.next().expect("the Tasks window's Close button");
        assert!(buttons.next().is_none(), "only one Close button");
        let close = button
            .split_once("data-p=\"")
            .and_then(|(_, rest)| rest.split_once('"'))
            .and_then(|(id, _)| id.parse().ok())
            .expect("Close is an actionable page control");
        page.act(Some((close, PageAction::Activate))).await;
        computer.shows(&[]).await;
        page.close();
    });
}

/// What `member`'s device is answered when it asks this computer's layout for `action` over its
/// link: a host action of this computer's, run in the member's run as them.
async fn asks_layout(
    member: &host::Member,
    action: &str,
    args: &serde_json::Value,
) -> Result<tilo_actions::InvocationUpdate, tilo_actions::remote::ActionCallError> {
    member
        .call(
            LAYOUT.0,
            tilo_actions::ActionAddress::new(LAYOUT.1, action),
            args,
        )
        .await
}

/// Whether the layout read `member`'s device asks for is answered.
async fn reads_layout(member: &host::Member) -> bool {
    matches!(
        asks_layout(member, "read", &json!({})).await,
        Ok(tilo_actions::InvocationUpdate::Succeeded { .. })
    )
}

/// Whether `answer` is this computer refusing the caller before the action ran: not permitted
/// on their grants, or refused as a caller this computer runs nothing for.
fn refused_here(
    answer: &Result<tilo_actions::InvocationUpdate, tilo_actions::remote::ActionCallError>,
) -> bool {
    matches!(
        answer,
        Err(tilo_actions::remote::ActionCallError::NotPermitted
            | tilo_actions::remote::ActionCallError::Refused { .. })
    )
}

/// A person the workspace lets read and nothing more asks this computer to place a window on
/// the layout: the host action runs in their run as them and is decided on what the workspace
/// grants them, so it is refused before the layout is touched, though this computer could
/// place it. What they may do, reading the layout, they are answered.
#[test]
fn a_members_run_changes_only_what_its_person_may() {
    host::run_with(&["tasks"], |host| async move {
        let workspace = host.workspace().to_owned();
        let (viewer, _, _) = host
            .other_member("Bo's laptop", &workspace, tilo_workspace_join::Role::Viewer)
            .await;
        let refused = asks_layout(&viewer, "place", &json!({ "app": TASKS })).await;
        assert!(
            refused_here(&refused),
            "a viewer's place is refused on their grants: {refused:?}"
        );
        assert!(reads_layout(&viewer).await, "a viewer reads the layout");
    });
}

/// The Close button of the Tasks window `page` shows, once it shows it.
async fn tasks_close(page: &Page) -> u32 {
    let shown = page
        .until("the page shows the window", |html| {
            button_in_window(html, "Tasks", "Close").is_some()
        })
        .await;
    button_in_window(&shown, "Tasks", "Close").unwrap()
}

/// `page`'s press of `close`, the Close of the Tasks window the computer shows, refused or
/// answered, leaves the window where it is (`why` names whose press it is).
async fn presses_close_to_no_avail(computer: &Computer, (page, close): (&Page, u32), why: &str) {
    if page
        .try_act(Some((close, PageAction::Activate)))
        .await
        .is_ok()
    {
        // Whatever the press set going has ended by the page's next answer.
        let _ = page.try_act(None).await;
    }
    assert_eq!(computer.window_apps().await, [TASKS], "{why}");
}

/// The person's own press of Close on their desktop page closes the window: the presses refused
/// before were refused for who pressed, not for what.
async fn the_persons_press_closes_it(host: &host::Host, computer: &Computer) {
    let page = Page::of(
        &host.daemon(),
        host.workspace(),
        &browser(host, host.workspace()).await,
    )
    .await;
    let shown = page
        .until("the person's page shows the window", |html| {
            button_in_window(html, "Tasks", "Close").is_some()
        })
        .await;
    let close = button_in_window(&shown, "Tasks", "Close").unwrap();
    page.act(Some((close, PageAction::Activate))).await;
    computer.shows(&[]).await;
    page.close();
}

/// The person revokes a browser's key while its desktop page is open: the open page changes
/// nothing from then on, and the key opens no page again.
#[test]
fn a_revoked_browser_key_acts_on_no_desktop_page() {
    host::run_with(&["shell", "tasks"], |host| async move {
        let (daemon, workspace) = (host.daemon(), host.workspace().to_owned());
        let computer = Computer::of(&daemon, &workspace);
        computer.open_first(host.person(), (TASKS, "Tasks")).await;
        let (key, cert) = host.certify(
            "Ada's old browser",
            tilo_user_identity::DeviceCapabilities::member(),
        );
        listed(&host, &workspace, (&key, &cert)).await;
        // The key is kept in the record of the person's devices, as every key their root
        // certifies is: where its revocation is written.
        tilo_workspace_service::workspaces::person_workspace::devices::keep(
            daemon.workspaces(),
            &cert,
        )
        .await
        .expect("the person's devices record keeps the browser's key");
        let reader = host::linked(&cert, &workspace);
        let page = Page::of(&daemon, &workspace, &reader).await;
        let close = tasks_close(&page).await;

        let revoke = tilo_actions::remote::InvokeRequest {
            argument: tilo_server_protocol::device_tickets::Revoke::retired(&hex::encode(
                cert.device_public_key,
            ))
            .argument(),
            ..tilo_actions::remote::InvokeRequest::plain(
                tilo_server_protocol::device_tickets::target(
                    tilo_server_protocol::device_tickets::REVOKE,
                ),
                serde_json::Map::new(),
            )
        };
        let revoked = host
            .dispatch()
            .invoke(&host.caller(), revoke)
            .await
            .expect("the dispatch answers")
            .expect("the person revokes the browser's key");
        assert!(
            matches!(
                revoked.status,
                tilo_actions::remote::ReceiptStatus::Completed { .. }
            ),
            "{revoked:?}"
        );
        presses_close_to_no_avail(
            &computer,
            (&page, close),
            "a revoked key's press closes nothing",
        )
        .await;
        page.close();
        let again = open(&daemon, &workspace, &reader).await;
        assert!(
            again.is_err(),
            "a revoked key opens no page: {:?}",
            again.map(|page| page.page)
        );
        the_persons_press_closes_it(&host, &computer).await;
    });
}

/// The workspace's owner removes a person: their device's run, which read the layout a moment
/// before, reads nothing from then on, and their browser opens no desktop page.
#[test]
fn a_removed_persons_keys_act_on_nothing_here() {
    host::run_with(&["shell", "tasks"], |host| async move {
        let (daemon, workspace) = (host.daemon(), host.workspace().to_owned());
        let (laptop, cert, root) = host
            .other_member("Bo's laptop", &workspace, tilo_workspace_join::Role::Editor)
            .await;
        assert!(
            reads_layout(&laptop).await,
            "a member's run reads the layout"
        );
        let (_, browser) = host::certified(
            &root,
            root.verifying_key().to_bytes(),
            "Bo's browser",
            tilo_user_identity::DeviceCapabilities::member(),
        );
        host.remove_person(&workspace, cert.user_public_key).await;
        assert!(
            !reads_layout(&laptop).await,
            "a removed person reads nothing here"
        );
        let again = open(&daemon, &workspace, &host::linked(&browser, &workspace)).await;
        assert!(
            again.is_err(),
            "a removed person opens no page: {:?}",
            again.map(|page| page.page)
        );
    });
}

/// A certificate naming the person that their root never signed opens no desktop page: a key
/// does not become the person by naming them.
#[test]
fn a_certificate_the_persons_root_never_signed_opens_no_desktop_page() {
    host::run_with(&["shell"], |host| async move {
        let (daemon, workspace) = (host.daemon(), host.workspace().to_owned());
        let mut person = [0; 32];
        hex::decode_to_slice(host.person(), &mut person).unwrap();
        // Someone else's root signs a certificate of their own, which is then made to name the
        // person: the signature is the other root's, over another person.
        let (_, mut forged) = host::stranger("Not Ada's browser");
        forged.user_public_key = person;
        let refused = open(&daemon, &workspace, &host::linked(&forged, &workspace)).await;
        assert!(
            refused.is_err(),
            "a certificate the person's root never signed opens nothing: {:?}",
            refused.map(|page| page.page)
        );
    });
}

/// An agent's key of another person of the workspace reaches no host action here: it acts for
/// that person on their own devices, so neither its link nor a desktop page runs it here, though
/// the person's own device reads the layout.
#[test]
fn another_persons_agent_key_reaches_no_host_action() {
    host::run_with(&["shell", "tasks"], |host| async move {
        let (daemon, workspace) = (host.daemon(), host.workspace().to_owned());
        let (laptop, _, root) = host
            .other_member("Bo's laptop", &workspace, tilo_workspace_join::Role::Editor)
            .await;
        let (key, agent) = host::certified(
            &root,
            root.verifying_key().to_bytes(),
            "Bo's assistant",
            tilo_user_identity::DeviceCapabilities::agent_grant(
                tilo_user_identity::AgentScope::AllWorkspaces,
            ),
        );
        let assistant = host.dial(key, Some(agent.clone()), &workspace).await;
        let refused = asks_layout(&assistant, "read", &json!({})).await;
        assert!(
            refused_here(&refused),
            "another person's agent is refused here: {refused:?}"
        );
        let opened = open(&daemon, &workspace, &host::linked(&agent, &workspace)).await;
        assert!(
            opened.is_err(),
            "another person's agent opens no page: {:?}",
            opened.map(|page| page.page)
        );
        assert!(
            reads_layout(&laptop).await,
            "the person's own device reads the layout"
        );
    });
}

/// The person's agent shows Tasks: the view stands on their layout through the layout's own
/// `place`, and the desktop page their browser opens shows its window, Tasks' own page in the
/// well.
#[test]
fn a_view_an_agent_shows_is_on_the_persons_desktop_page() {
    host::run_with(&["shell", "tasks"], |host| async move {
        let (daemon, workspace) = (host.daemon(), host.workspace().to_owned());
        let agent = host.agent();
        let (opened, failed) = act(&agent, "tasks#open", json!({})).await;
        assert!(!failed, "the agent opens Tasks: {opened}");

        let computer = Computer::of(&daemon, &workspace);
        computer.shows(&[TASKS]).await;

        let page = Page::of(&daemon, &workspace, &browser(&host, &workspace).await).await;
        let tasks_page = format!("src=\"/w/{workspace}/tasks");
        page.until(
            "the window the agent showed is on the page, Tasks' own page in the well",
            |html| {
                windows(html)
                    .iter()
                    .any(|window| window.contains(&tasks_page))
            },
        )
        .await;
        page.close();
    });
}

/// The layout's own actions, as any caller reaches them: a person places a window, reads the
/// layout with it on, and closes it, and the computer follows each step.
#[test]
fn the_layouts_actions_place_read_and_close_a_window() {
    host::run_with(&["tasks"], |host| async move {
        let (daemon, workspace) = (host.daemon(), host.workspace().to_owned());
        let key = host.key("Ada's script");
        let computer = Computer::of(&daemon, &workspace);
        let call = |path: &'static str, args: serde_json::Value| {
            let (key, workspace) = (&key, workspace.clone());
            async move {
                let result = key
                    .tool(
                        "tilo_do",
                        &json!({"workspace": workspace, "path": path, "args": args}),
                    )
                    .await;
                let text: String = result["content"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|part| part["text"].as_str())
                    .collect();
                assert!(
                    !result["isError"].as_bool().unwrap_or(false),
                    "{path}: {text}"
                );
                text
            }
        };

        call("layout#place", json!({ "app": TASKS })).await;
        computer.shows(&[TASKS]).await;

        let read = call("layout#read", json!({})).await;
        assert!(read.contains(TASKS), "the layout reads the window: {read}");
        let window = computer
            .layout()
            .await
            .and_then(|layout| tilo_desktop_model::shared_resource::read(&layout, None))
            .and_then(|layout| layout.tree.tabs().next().map(|tab| tab.id.to_string()))
            .expect("the window is on the layout");

        call("layout#close", json!({ "window": window })).await;
        computer.shows(&[]).await;
    });
}

/// The layout's own arranging actions: the shell of the person's desktop page carries a drag on
/// a window there to `position`, and a drag of its edge to `size`, as it does on a device. Each
/// is one change of the workspace's layout, and the person's computer reads the window where the
/// page left it.
#[test]
fn the_layouts_actions_move_and_size_a_window() {
    host::run_with(&["tasks"], |host| async move {
        let (daemon, workspace) = (host.daemon(), host.workspace().to_owned());
        let computer = Computer::of(&daemon, &workspace);
        computer.open_first(host.person(), (TASKS, "Tasks")).await;
        let window = computer
            .window_of(TASKS)
            .await
            .expect("the window is on the layout");
        let key = host.key("Ada's script");
        let call = |path: &'static str, args: serde_json::Value| {
            let (key, workspace) = (&key, workspace.clone());
            async move {
                let result = key
                    .tool(
                        "tilo_do",
                        &json!({"workspace": workspace, "path": path, "args": args}),
                    )
                    .await;
                let text: String = result["content"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|part| part["text"].as_str())
                    .collect();
                assert!(
                    !result["isError"].as_bool().unwrap_or(false),
                    "{path}: {text}"
                );
                text
            }
        };

        // A drag let it go at a point on the canvas.
        call(
            "layout#position",
            json!({ "window": window.to_string(), "x": 120, "y": 84 }),
        )
        .await;
        tilo_test_env::within("the computer reads the window where it was moved", async {
            loop {
                if computer
                    .arranged(window)
                    .await
                    .is_some_and(|place| place.x == 120 && place.y == 84)
                {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await;

        // A drag of its edge gave it a size.
        call(
            "layout#size",
            json!({ "window": window.to_string(), "width": 800, "height": 600 }),
        )
        .await;
        let sized = tilo_test_env::within("the computer reads the window at its new size", async {
            loop {
                if let Some(place) = computer.arranged(window).await
                    && (place.width, place.height) == (800, 600)
                {
                    return place;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await;
        assert_eq!(
            (sized.x, sized.y),
            (120, 84),
            "sizing it keeps the corner the drag put it at"
        );
    });
}

/// The person picks the shell's canvas (its `frames` style) as their own way of showing the
/// layout, through the shell's own action: their desktop page draws the canvas, the window on
/// it showing its app's own page in the well.
#[test]
fn the_desktop_page_draws_the_canvas_a_person_picked() {
    host::run_with(&["shell", "tasks"], |host| async move {
        let (daemon, workspace) = (host.daemon(), host.workspace().to_owned());
        Computer::of(&daemon, &workspace)
            .open_first(host.person(), (TASKS, "Tasks"))
            .await;
        let key = host.key("Ada's script");
        let picked = key
            .tool(
                "tilo_do",
                &json!({
                    "workspace": workspace,
                    "path": "shell#show_style",
                    "args": {"style": "so.tilo.shell:frames"},
                }),
            )
            .await;
        assert!(
            !picked["isError"].as_bool().unwrap_or(false),
            "she picks the canvas: {picked}"
        );

        let page = Page::of(&daemon, &workspace, &browser(&host, &workspace).await).await;
        let tasks_page = format!("src=\"/w/{workspace}/tasks");
        page.until(
            "the canvas, Tasks' window on it showing Tasks' own page",
            |html| {
                labelled(html, "Canvas").is_some()
                    && windows(html)
                        .iter()
                        .any(|window| window.contains(&tasks_page))
            },
        )
        .await;
        page.close();
    });
}

/// A style package installed while the computer's shell and the desktop page follow the device's
/// styles reaches both, with no restart: one resource the daemon publishes from the device's
/// store, read by each where it is.
#[test]
fn a_style_installed_while_readers_follow_reaches_each_of_them() {
    host::run_with(&["shell", "tasks"], |host| async move {
        let (daemon, workspace) = (host.daemon(), host.workspace().to_owned());
        let own = own_workspace(&host);
        let computer = Computer::of(&daemon, &workspace);
        computer.open_first(host.person(), (TASKS, "Tasks")).await;
        let (revision, offered) = computer.styles(&own, None).await;
        for name in ["strips", "frames", "frameless", "desktop"] {
            let style = format!("{SHELL}:{name}");
            assert!(
                offered.offered.iter().any(|offered| offered.style == style),
                "the device offers the shell's {name}: {offered:?}"
            );
        }
        let page = Page::of(&daemon, &workspace, &browser(&host, &workspace).await).await;

        // The person's agent installs a package of theirs while both follow the styles.
        tokio::task::spawn_blocking(|| host::apps::install_source("timeline", TIMELINE))
            .await
            .unwrap();

        // The computer's shell, following past what it read, is told of it.
        let timeline = tilo_test_env::within("the computer's shell is offered the style", async {
            let mut after = revision;
            loop {
                let (moved, offered) = computer.styles(&own, after.clone()).await;
                if let Some(found) = offered
                    .offered
                    .into_iter()
                    .find(|offered| offered.style == "atest.timeline:timeline")
                {
                    return found;
                }
                after = moved;
            }
        })
        .await;
        assert!(timeline.loads, "the style loads: {timeline:?}");
        assert_eq!(
            timeline.line, "Timeline of the layout",
            "named by its doc line"
        );

        // The page's style menu lists it beside the shell's own.
        let whole = page.opened.body.clone();
        let menu = style_menu(&whole).unwrap_or_else(|| panic!("the page's style menu: {whole}"));
        let listed = page.act(Some((menu, PageAction::Activate))).await;
        // The menu the press opened stands in that press's answer: its rows are part of what the
        // page was answered, the shell's own styles among them.
        assert!(
            labelled(&listed, &style_line(STRIPS)).is_some(),
            "the menu a press opens stands in that press's answer: {listed}"
        );
        if labelled(&listed, "Timeline of the layout").is_none() {
            page.until("the page's menu lists the installed style", |html| {
                labelled(html, "Timeline of the layout").is_some()
            })
            .await;
        }
        page.close();
    });
}

/// The person's agent picks the canvas through the shell's own `show_style`, and the person picks
/// the strips back with a press on their desktop page: each is the one action on the shell's
/// record in their own workspace. The document it changes is named as the store names it, the
/// name the computer's shell merges it under, so the computer shows each pick, and so does the page.
#[test]
fn an_agents_pick_and_a_press_change_the_shells_record_the_computer_merges() {
    host::run_with(&["shell", "tasks"], |host| async move {
        let (daemon, workspace) = (host.daemon(), host.workspace().to_owned());
        let own = own_workspace(&host);
        let computer = Computer::of(&daemon, &workspace);
        computer.open_first(host.person(), (TASKS, "Tasks")).await;
        let _ = computer.writes(&own, SHELL).await;

        let agent = host.agent();
        let (picked, failed) = act(&agent, "shell#show_style", json!({ "style": FRAMES })).await;
        assert!(!failed, "the agent picks the canvas: {picked}");
        let document = computer.picked(&own, FRAMES).await;
        // The shell's record is the person's own: its document, as the store of their own
        // workspace places it, is read by every member of that workspace, and its one member is
        // the person, so it is read by their own devices and no one else's.
        assert_eq!(
            collab_types::store_document_readers(&document),
            Some(collab_types::EVERY_MEMBER),
            "the shell's document is read by its workspace's members: {document}"
        );
        let people: Vec<String> = daemon
            .workspaces()
            .policy_of(&own)
            .await
            .expect("the person's own workspace's policy reads")
            .people()
            .into_iter()
            .map(|(person, _)| person)
            .collect();
        assert_eq!(
            people,
            [host.person()],
            "the person's own workspace has them alone as its member"
        );

        let page = Page::of(&daemon, &workspace, &browser(&host, &workspace).await).await;
        let canvas = page
            .until("the page draws the canvas the agent picked", |html| {
                labelled(html, "Canvas").is_some()
            })
            .await;

        // The person presses the strips in the page's menu: the same action, as them.
        let whole = format!("{}{canvas}", page.opened.body);
        let menu = style_menu(&whole).unwrap_or_else(|| panic!("the page's style menu: {whole}"));
        let strips = style_line(STRIPS);
        let listed = page.act(Some((menu, PageAction::Activate))).await;
        // The menu stands in that press's answer, with the rows the person picks from: the
        // shell's own styles are there without waiting for another frame.
        let row = labelled(&listed, &strips).unwrap_or_else(|| {
            panic!("the menu a press opens stands in that press's answer: {listed}")
        });
        page.act(Some((row, PageAction::Activate))).await;
        let pressed = computer.picked(&own, STRIPS).await;
        assert_eq!(
            pressed, document,
            "the press changes the document the agent's pick changed: one record"
        );
        page.until("the page draws the strips the person pressed", |html| {
            labelled(html, "Canvas").is_none()
        })
        .await;
        page.close();
    });
}

/// What a person's shell keeps is read whole by a call they sign on their own shell record, as
/// their page on another member's computer asks it of their devices: a device that keeps their
/// own workspace answers the documents of its store that hold the shell's resources, each whole,
/// the style they picked among them. Someone else's key reads none of it.
#[test]
fn a_persons_signed_read_of_their_shell_record_answers_what_their_shell_keeps() {
    host::run_with(&["shell", "tasks"], |host| async move {
        use tilo_actions::remote::{
            ActionProvider as _, InvokeArgument, InvokeRequest, ReceiptStatus, RemoteActionTarget,
        };
        let (daemon, workspace) = (host.daemon(), host.workspace().to_owned());
        let own = own_workspace(&host);
        let computer = Computer::of(&daemon, &workspace);
        computer.open_first(host.person(), (TASKS, "Tasks")).await;
        let _ = computer.writes(&own, SHELL).await;
        let agent = host.agent();
        let (picked, failed) = act(&agent, "shell#show_style", json!({ "style": FRAMES })).await;
        assert!(!failed, "the agent picks the canvas: {picked}");
        let document = computer.picked(&own, FRAMES).await;

        let record = collab_types::record_id::person_document_for_workspace(
            &format!("tl.{SHELL}"),
            uuid::Uuid::parse_str(&workspace).unwrap(),
        );
        let read = |caller: &Caller| {
            let request = InvokeRequest {
                asks: false,
                invocation: tilo_actions::InvocationId::new(),
                target: RemoteActionTarget {
                    provider: SHELL.into(),
                    address: tilo_actions::ActionAddress::new(
                        &record,
                        collab_types::ShellRecordCall::Read.action(),
                    ),
                },
                argument: InvokeArgument::None,
                context: None,
                confirmation: None,
                revision: None,
                on_behalf_of: None,
                wait_ms: None,
                appearance: None,
                signed: None,
            };
            answered(daemon.workspaces().device_actions().invoke(caller, request))
        };
        // As this device's actions are handed a call the person's browser signed and their
        // signature admitted: as that key, from another device, in their own workspace.
        let (_, cert) = browser(&host, &own).await;
        let theirs = Caller::authenticated(cert.user_public_key, cert.device_public_key)
            .from_another_device()
            .in_workspace(&own);
        let receipt = read(&theirs).await.expect("their read is answered");
        let ReceiptStatus::Completed { output } = receipt.status else {
            panic!("the read completes: {:?}", receipt.status);
        };
        let Some(serde_json::Value::String(readings)) = output.value else {
            panic!("a read answers its readings");
        };
        let readings: serde_json::Value = serde_json::from_str(&readings).unwrap();
        let records = readings["records"].as_array().unwrap();
        assert!(
            records.iter().all(|read| read["record"]
                .as_str()
                .is_some_and(collab_types::is_store_document)),
            "each is a document of their own workspace's store: {readings}"
        );
        let held = records
            .iter()
            .find(|read| read["record"] == document.as_str())
            .unwrap_or_else(|| panic!("the document their pick changed is read: {readings}"));
        let bytes = hex::decode(held["document"].as_str().unwrap()).unwrap();
        assert!(
            shows_style(&document, bytes, FRAMES),
            "whole, with the style they picked"
        );

        // A stranger's key, admitted to nothing of theirs, reads none of it.
        let stranger = ed25519_dalek::SigningKey::from_bytes(&[9; 32]);
        let (_, other) = host::certified(
            &stranger,
            stranger.verifying_key().to_bytes(),
            "a stranger's browser",
            tilo_user_identity::DeviceCapabilities::member(),
        );
        let strangers = Caller::authenticated(other.user_public_key, other.device_public_key)
            .from_another_device()
            .in_workspace(&own);
        let strangers_read = read(&strangers).await;
        if let Ok(receipt) = &strangers_read {
            let ReceiptStatus::Completed { output } = &receipt.status else {
                panic!("a stranger's read is refused or completes: {receipt:?}");
            };
            let readings = output.value.as_ref().and_then(serde_json::Value::as_str);
            let readings: serde_json::Value =
                serde_json::from_str(readings.unwrap_or("null")).unwrap();
            assert_eq!(
                readings["records"].as_array().map(Vec::len),
                Some(0),
                "a stranger reads nothing of theirs: {readings}"
            );
        }
    });
}

/// A call on `asked`'s own shell record, signed by the browser holding `key` and `cert` as its
/// page script signs it (`signedOwnRecord`).
fn signed_own_record(
    (key, cert): (&ed25519_dalek::SigningKey, &DeviceCert),
    asked: &tilo_server_protocol::page::OwnRecordAsk,
) -> tilo_actions::remote::SignedCall {
    use ed25519_dalek::Signer as _;
    use tilo_actions::remote::signed_invocation::{
        InvocationStatement, SignedInvocation, argument_hash,
    };
    let statement = InvocationStatement {
        workspace: asked.workspace.clone(),
        invocation: tilo_actions::InvocationId::new(),
        target: tilo_actions::remote::RemoteActionTarget {
            provider: SHELL.into(),
            address: tilo_actions::ActionAddress::new(&asked.record, &asked.action),
        },
        arguments: argument_hash(&asked.argument),
        on_behalf_of: None,
        issued_at_ns: tilo_clock::unix_now_ns(),
        signer: cert.device_public_key,
    };
    let signature = key.sign(&statement.signing_message()).to_bytes();
    tilo_actions::remote::SignedCall {
        signed: SignedInvocation::new(statement, signature, postcard::to_allocvec(cert).unwrap()),
        argument: Some(asked.argument.clone()),
        allowed: None,
        salt: None,
    }
}

/// The first call on their own shell record that another member's page on this computer asks
/// its browser to sign, once the page's shell asks it.
async fn own_record_ask(
    daemon: &Arc<Daemon>,
    page: &Page,
) -> tilo_server_protocol::page::OwnRecordAsk {
    let pages = daemon.pages().unwrap();
    tilo_test_env::within("the member's shell asks for their own records", async {
        loop {
            let asked = pages.take_own_record_asks(page.workspace, page.opened.page);
            if let Some(first) = asked.into_iter().next() {
                return first;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
}

/// Another member's desktop page on this computer, opened by their browser, whose root `root`
/// certified it: the page, and the browser's key and certificate. The browser signs the read of
/// their own shell record its shell asks first, as their page script does.
async fn own_desktop_page(
    host: &host::Host,
    (person, root): (&DeviceCert, &ed25519_dalek::SigningKey),
) -> (Page, (ed25519_dalek::SigningKey, DeviceCert)) {
    let (daemon, workspace) = (host.daemon(), host.workspace().to_owned());
    let browser = host::certified(
        root,
        person.user_public_key,
        "their browser",
        tilo_user_identity::DeviceCapabilities::member(),
    );
    // A web sign-in lists the browser on the page's workspace, as it lists the person's own.
    daemon
        .workspaces()
        .enter(&workspace, (&browser.1, &browser.0))
        .await
        .expect("their browser lists itself in the workspace");
    let page = Page::of(&daemon, &workspace, &host::linked(&browser.1, &workspace)).await;
    let asked = own_record_ask(&daemon, &page).await;
    daemon.pages().unwrap().answer_own_record(
        page.opened.page,
        asked.request_id,
        tilo_server_protocol::page::OwnRecordSigned::Signed(Box::new(signed_own_record(
            (&browser.0, &browser.1),
            &asked,
        ))),
    );
    (page, browser)
}

/// Another member's desktop page on this computer runs their shell on its process's memory
/// alone: it asks for their own shell records over its line, and the computer has the browser
/// that shows the page sign exactly that call, on their own workspace and record, before it
/// carries it to their devices. Their devices here answer nothing of it, and the computer keeps
/// nothing of their own workspace.
#[test]
fn another_members_page_asks_their_browser_to_sign_the_read_of_their_own_desktop() {
    host::run_with(&["shell", "tasks"], |host| async move {
        let (daemon, workspace) = (host.daemon(), host.workspace().to_owned());
        let computer = Computer::of(&daemon, &workspace);
        computer.open_first(host.person(), (TASKS, "Tasks")).await;
        let (_laptop, bo, root) = host
            .other_member("Bo's laptop", &workspace, tilo_workspace_join::Role::Editor)
            .await;
        let browser = host::certified(
            &root,
            bo.user_public_key,
            "Bo's browser",
            tilo_user_identity::DeviceCapabilities::member(),
        );
        let page = Page::of(&daemon, &workspace, &host::linked(&browser.1, &workspace)).await;
        let pages = daemon.pages().unwrap();
        let asked = tilo_test_env::within("Bo's shell asks for his own records", async {
            loop {
                let asked = pages.take_own_record_asks(page.workspace, page.opened.page);
                if let Some(first) = asked.into_iter().next() {
                    return first;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await;
        let own = tilo_server_protocol::servers::person_workspace_id(&bo.user_public_key);
        assert_eq!(asked.workspace, own, "the call is on his own workspace");
        assert_eq!(
            asked.record,
            collab_types::record_id::person_document_for_workspace(
                &format!("tl.{SHELL}"),
                uuid::Uuid::parse_str(&workspace).unwrap(),
            ),
            "on his own shell record for this desktop"
        );
        assert_eq!(asked.action, collab_types::ShellRecordCall::Read.action());
        pages.answer_own_record(
            page.opened.page,
            asked.request_id,
            tilo_server_protocol::page::OwnRecordSigned::Signed(Box::new(signed_own_record(
                (&browser.0, &browser.1),
                &asked,
            ))),
        );
        // His page still shows the workspace's desktop, which this computer holds as one of its
        // members; his own workspace is none it holds.
        page.until("his page shows the workspace's desktop", |html| {
            labelled(html, "Launcher").is_some()
        })
        .await;
        assert!(
            daemon.workspaces().state(&own).await.is_none(),
            "the computer keeps nothing of his own workspace"
        );
        page.close();
    });
}

/// Where the person's own devices give no answer, their page says so and offers to try again: it
/// shows nothing of the computer's in place of their desktop, and a try again is a second call
/// their browser signs, carried to their devices as the first was.
#[test]
fn a_page_whose_persons_devices_do_not_answer_says_so_and_tries_again() {
    host::run_with(&["shell", "tasks"], |host| async move {
        let (daemon, workspace) = (host.daemon(), host.workspace().to_owned());
        let computer = Computer::of(&daemon, &workspace);
        computer.open_first(host.person(), (TASKS, "Tasks")).await;
        let (_laptop, bo, root) = host
            .other_member("Bo's laptop", &workspace, tilo_workspace_join::Role::Editor)
            .await;
        let browser = host::certified(
            &root,
            bo.user_public_key,
            "Bo's browser",
            tilo_user_identity::DeviceCapabilities::member(),
        );
        let page = Page::of(&daemon, &workspace, &host::linked(&browser.1, &workspace)).await;
        let pages = daemon.pages().unwrap();
        let first = own_record_ask(&daemon, &page).await;
        pages.answer_own_record(
            page.opened.page,
            first.request_id,
            tilo_server_protocol::page::OwnRecordSigned::Refused("no key here".into()),
        );
        let html = page
            .until("his page says his devices gave no answer", |html| {
                html.contains("Your devices aren&#39;t reachable")
            })
            .await;
        let again = labelled(&html, "Try again").expect("the page offers to try again");
        page.act(Some((again, PageAction::Activate))).await;
        let second = own_record_ask(&daemon, &page).await;
        assert_ne!(
            second.request_id, first.request_id,
            "a second call is asked"
        );
        pages.answer_own_record(
            page.opened.page,
            second.request_id,
            tilo_server_protocol::page::OwnRecordSigned::Signed(Box::new(signed_own_record(
                (&browser.0, &browser.1),
                &second,
            ))),
        );
        // His devices answer nothing here (his laptop serves no actions), so the second try,
        // carried as the first was, ends where the first did: the page says so again, and
        // shows nothing of this computer's in place of his desktop.
        page.until(
            "his page says again that his devices gave no answer",
            |html| html.contains("Your devices aren&#39;t reachable"),
        )
        .await;
        assert!(
            daemon.workspaces().state(&second.workspace).await.is_none(),
            "the computer keeps nothing of his own workspace"
        );
        page.close();
    });
}

/// The device's styles are read by the person's own workspace's rules: the person reads them where
/// they are not this device acting for itself, as their desktop page does, and a stranger is
/// refused; where the device's folders stand is this device's alone.
#[test]
fn the_styles_are_read_by_the_person_workspaces_rules() {
    host::run_with(&["shell"], |host| async move {
        use tilo_actions::remote::{ActionCallError, ResourceAddress, ResourceCopy};
        let own = own_workspace(&host);
        // The device reads its styles off the start: the shell's are offered once that read
        // ends, as a reader following them sees.
        let computer = Computer::of(&host.daemon(), host.workspace());
        tilo_test_env::within("the device offers the shell's styles", async {
            let mut after = None;
            loop {
                let (moved, offered) = computer.styles(&own, after).await;
                if offered
                    .offered
                    .iter()
                    .any(|offered| offered.style == FRAMES)
                {
                    break;
                }
                after = moved;
            }
        })
        .await;
        let reads = host
            .dispatch()
            .resource_reads()
            .expect("the dispatch answers reads");
        let read = |caller: Caller, app: &str| {
            let address = ResourceAddress {
                workspace: own.clone(),
                app: app.to_owned(),
                record: String::new(),
            };
            let reads = std::sync::Arc::clone(&reads);
            let caller = caller.in_workspace(own.clone());
            async move { reads.read(&caller, &address).await }
        };
        let styles = tilo_workspace_service::styles::STYLES_APP;
        let person = Caller::local_person(host.person());
        let theirs = read(person.clone(), styles)
            .await
            .expect("the person reads them by their workspace's rules");
        let ResourceCopy::Reading { value, .. } = theirs else {
            panic!("the styles read as a reading: {theirs:?}");
        };
        let offered: tilo_workspace_service::styles::StyleList =
            serde_json::from_value(value).unwrap();
        assert!(
            offered
                .offered
                .iter()
                .any(|offered| offered.style == FRAMES),
            "{offered:?}"
        );
        let (_, stranger) = host::stranger("Someone else's laptop");
        let refused = read(
            Caller::authenticated(stranger.user_public_key, stranger.device_public_key),
            styles,
        )
        .await;
        assert!(
            matches!(refused, Err(ActionCallError::Refused { .. })),
            "a stranger reads nothing of the person's: {refused:?}"
        );
        let folders = read(person, tilo_workspace_service::files::FOLDERS_APP).await;
        assert!(
            matches!(folders, Err(ActionCallError::Refused { .. })),
            "where this device's folders stand is its own: {folders:?}"
        );
    });
}

/// `app`'s `document` of `workspace`, whole, as a shell reads it through the daemon's resource
/// read: `None` while the workspace has none of it.
/// Whether the shell's store document `document`, whole as `bytes`, holds a resource whose
/// style is `style` now, read as a store of the workspace reads it: the document's saved bytes
/// are compressed once they grow, and keep the styles it showed before.
fn shows_style(document: &str, bytes: Vec<u8>, style: &str) -> bool {
    let store = tilo_resource_store::LocalPort::in_memory();
    store
        .take_documents(vec![(document.to_owned(), bytes)])
        .expect("the shell's document reads as a store's");
    let shown = json!({ "One": { "Text": style } });
    store.resources().into_iter().any(|(_, _, resource)| {
        resource
            .fields
            .get("style")
            .is_some_and(|cell| serde_json::to_value(cell).ok().as_ref() == Some(&shown))
    })
}

async fn shell_document(
    shell: &runtime_collab::ShellClient,
    workspace: &str,
    app: &str,
    document: &str,
) -> Option<Vec<u8>> {
    use tilo_actions::remote::{ReadAnswer, RemoteActionMessage, ResourceReadRequest};
    let message = RemoteActionMessage::ResourceRead {
        correlation: 0,
        on_behalf_of: None,
        read: ResourceReadRequest {
            workspace: workspace.to_owned(),
            app: app.to_owned(),
            record: document.to_owned(),
            joined: false,
            after: None,
            wait_ms: None,
            answer: ReadAnswer::Document,
        },
    };
    let reply = shell.act(None, message).await.unwrap();
    let frame = reply;
    let RemoteActionMessage::ResourceReading {
        result: Ok(readings),
        ..
    } = frame
    else {
        return None;
    };
    let readings: serde_json::Value = serde_json::from_str(&readings).unwrap();
    let bytes = readings["records"][0]["document"].as_str()?;
    Some(hex::decode(bytes).unwrap())
}

/// A page's launcher lists exactly the apps its person may open, decided by the device as them:
/// the owner reads the apps installed here, a second person denied one reads exactly the other.
#[test]
fn a_pages_launcher_lists_exactly_the_apps_its_person_may_open() {
    host::run_with(&["shell", "files", "tasks", "notes"], |host| async move {
        let (daemon, workspace) = (host.daemon(), host.workspace().to_owned());
        let computer = Computer::of(&daemon, &workspace);
        computer.open_first(host.person(), (TASKS, "Tasks")).await;

        let page = Page::of(&daemon, &workspace, &browser(&host, &workspace).await).await;
        let listed = page.open_launcher().await;
        let apps = launcher_apps(&listed);
        assert_eq!(
            apps,
            [FILES, NOTES, TASKS],
            "the owner's launcher lists {apps:?}; the apps they may open are {:?}",
            [FILES, NOTES, TASKS]
        );

        let notes_row = listed_app(&listed, NOTES)
            .unwrap_or_else(|| panic!("the launcher's row for Notes, by its app id: {listed}"));
        page.act(Some((notes_row, PageAction::Activate))).await;
        computer.shows(&[TASKS, NOTES]).await;

        // A second person, who may open Notes but not Tasks: their page lists exactly theirs,
        // read from their laptop, the device the workspace knows them by.
        let (_laptop, bo, root) = host
            .other_member("Bo's laptop", &workspace, tilo_workspace_join::Role::Editor)
            .await;
        let workspaces = daemon.workspaces();
        workspaces
            .change(
                &workspace,
                (workspaces.device_cert(), rand::random()),
                tilo_action_policy::Change::Grant(tilo_action_policy::Grant::new(
                    "tasks-not-for-bo",
                    tilo_action_policy::Grantee::person(hex::encode(bo.user_public_key)),
                    tilo_action_policy::TreePath::workspace(&workspace).app(TASKS),
                    tilo_action_types::KindSet::ALL,
                    tilo_action_policy::Answer::Deny,
                    tilo_action_policy::Grantee::person(host.person().to_owned()),
                )),
            )
            .await
            .expect("the workspace takes the owner's answer");
        // His page asks his own devices for his desktop with a read his browser signs; the apps
        // its launcher lists are the workspace's, as this computer decides them for him, whether
        // or not his devices answer.
        let (theirs, _) = own_desktop_page(&host, (&bo, &root)).await;
        // His laptop here serves no actions, so his page says his devices gave no answer; the
        // launcher opens over that as over any desktop.
        theirs
            .until("his page says his devices gave no answer", |html| {
                html.contains("Your devices aren&#39;t reachable")
            })
            .await;
        let their_apps = launcher_apps(&theirs.open_launcher().await);
        assert_eq!(
            their_apps,
            [FILES, NOTES],
            "the second person's launcher lists {their_apps:?}; the apps they may open are {:?}, \
             not the Tasks they were denied",
            [FILES, NOTES]
        );
        let apps = launcher_apps(&page.open_launcher().await);
        assert_eq!(
            apps,
            [FILES, NOTES, TASKS],
            "the owner's launcher lists {apps:?}; the apps they may open are {:?}",
            [FILES, NOTES, TASKS]
        );
        theirs.close();
        page.close();
    });
}

/// One page's flow: a dock tile brings its window forward in its person's own view, on the press
/// they signed; a press nobody signed, one signed for another call, and another member's ask
/// leave the window in front where it was. Closing the window in front brings the one beside it
/// forward in her view.
#[test]
fn a_pages_dock_brings_a_window_forward_on_its_persons_signed_press() {
    host::run_with(&["shell", "tasks", "notes"], |host| async move {
        let (daemon, workspace) = (host.daemon(), host.workspace().to_owned());
        let person = host.person().to_owned();
        let computer = Computer::of(&daemon, &workspace);
        computer.open_first(&person, (TASKS, "Tasks")).await;
        let page = Page::of(&daemon, &workspace, &browser(&host, &workspace).await).await;
        let shown = page
            .until("the window is on the page", |html| {
                button_in_window(html, "Tasks", "Close").is_some()
            })
            .await;
        let close = button_in_window(&shown, "Tasks", "Close")
            .unwrap_or_else(|| panic!("the window's Close button: {shown}"));

        // Notes opens from the launcher, and stands in front of Tasks.
        let listed = page.open_launcher().await;
        let notes_row = listed_app(&listed, NOTES)
            .unwrap_or_else(|| panic!("the launcher's row for Notes, by its app id: {listed}"));
        page.act(Some((notes_row, PageAction::Activate))).await;
        computer.shows(&[TASKS, NOTES]).await;
        let (tasks, notes) = (
            computer
                .window_of(TASKS)
                .await
                .expect("Tasks stands on the layout"),
            computer
                .window_of(NOTES)
                .await
                .expect("Notes stands on the layout"),
        );
        assert_eq!(
            computer.front(host.person()).await,
            Some(notes),
            "the window the launcher opened stands in front"
        );
        let whole = page
            .until("the dock's tile for Tasks", |html| {
                labelled(html, "Tasks").is_some()
            })
            .await;
        let tile =
            labelled(&whole, "Tasks").unwrap_or_else(|| panic!("the dock's Tasks tile: {whole}"));

        // A press nobody signed, and one signed for another call than the tile's, move nothing.
        let _ = page.try_act(Some((tile, PageAction::Activate))).await;
        let _ = page
            .press_signed(
                &host,
                &host.browser_key(),
                (&whole, tile),
                Some("not-the-tiles-call"),
            )
            .await;
        let _ = page.try_act(None).await;
        assert_eq!(
            computer.front(&person).await,
            Some(notes),
            "a press she did not sign for the tile leaves her front window as it was"
        );

        // Another member, from his own device, asks this computer to bring Tasks forward: he
        // reaches only his own view, never hers, and with no press of his signed for it not
        // even that.
        let (bo, _, _) = host
            .other_member("Bo's laptop", &workspace, tilo_workspace_join::Role::Editor)
            .await;
        let asked = asks_layout(&bo, "activate", &json!({ "window": tasks.to_string() })).await;
        assert!(
            !matches!(asked, Ok(tilo_actions::InvocationUpdate::Succeeded { .. })),
            "another member's unsigned activate is not carried out: {asked:?}"
        );
        assert_eq!(
            computer.front(&person).await,
            Some(notes),
            "another member leaves her front window as it was"
        );

        // Her own signed press on the tile brings Tasks forward, in her view.
        page.press_signed(&host, &host.browser_key(), (&whole, tile), None)
            .await
            .expect("her signed press is taken");
        tilo_test_env::within("her view follows her press", async {
            loop {
                if computer.front(host.person()).await == Some(tasks) {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await;

        // Her press on the window's Close closes it, and Notes comes forward in her view.
        page.act(Some((close, PageAction::Activate))).await;
        computer.shows(&[NOTES]).await;
        assert_eq!(
            computer.front(&person).await,
            Some(notes),
            "with Tasks closed, Notes stands in front for her"
        );
        page.close();
    });
}

/// A press on an element the page no longer carries answers the page whole, numbered afresh: her
/// press on a window's Close closes it, and the view loses the frame she pressed from.
#[test]
fn a_stale_press_draws_the_page_again() {
    host::run_with(&["shell", "tasks"], |host| async move {
        let (daemon, workspace) = (host.daemon(), host.workspace().to_owned());
        let computer = Computer::of(&daemon, &workspace);
        computer.open_first(host.person(), (TASKS, "Tasks")).await;
        let page = Page::of(&daemon, &workspace, &browser(&host, &workspace).await).await;
        let close = tasks_close(&page).await;
        page.act(Some((close, PageAction::Activate))).await;
        computer.shows(&[]).await;
        let fresh = page.act(Some((close, PageAction::Activate))).await;
        assert_eq!(
            fresh.matches("class=\"tilo-view\"").count(),
            1,
            "a press on an element the page no longer carries is answered the page whole: {fresh}"
        );
        page.close();
    });
}

/// An act for an element the page never numbered is not an empty change: the window answers that
/// it numbers no such element, and the page is refused with that sentence.
#[test]
fn an_act_for_an_element_a_page_does_not_number_is_refused() {
    host::run_with(&["shell", "tasks"], |host| async move {
        let (daemon, workspace) = (host.daemon(), host.workspace().to_owned());
        let page = Page::of(&daemon, &workspace, &browser(&host, &workspace).await).await;
        let refused = page
            .try_act(Some((u32::MAX, PageAction::Activate)))
            .await
            .expect_err("the page refuses an act for an element it does not number");
        assert!(
            matches!(
                &refused,
                PageRefusal::Unavailable(reason) if reason.contains("numbers no element")
            ),
            "the refusal says which element it named: {refused:?}"
        );
        page.close();
    });
}
