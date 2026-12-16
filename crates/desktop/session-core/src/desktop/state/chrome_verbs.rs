//! The chrome's published verbs that change the desktop: the session carries them out on the
//! desktop it owns, whichever shell draws it. What is left to a shell is only what it draws itself
//! (the overview, the About sheet, the bar's menus and panels), which [`Carried::Shell`] hands back.

use std::cell::RefCell;
use std::rc::Rc;

use tilo_desktop_model::commands::DesktopCommand;
use tilo_desktop_model::{Layout, Strip, StripId, Workspace, WorkspaceId};
use ui::shortcut_table::{FixedAction, ShortcutAction};
use ui::window_toolbar::SearchOpening;
use ui::window_toolbar::ToolbarEvent;

use super::DesktopHandle;
use super::shortcuts::Performed;
use crate::desktop::host::contract::{DesktopAsk, JOIN_WORKSPACE, WORKSPACE_SETTINGS};
use crate::desktop::i18n::{t, t_args};
use crate::desktop::navigation::ChromeEffect;
use crate::desktop::{names, workspace_names};

/// The window `tab` names, by its decimal id, or why it is no window.
fn win(tab: &str) -> Result<u64, String> {
    tab.trim()
        .parse()
        .map_err(|_| format!("{tab} is no window"))
}

/// What became of a chrome verb the desktop was asked to carry out.
#[derive(Clone, Debug, PartialEq)]
pub enum Carried {
    /// The desktop carried it out, or said why it could not.
    Done,
    /// Carried out, answering this (a branched workspace's id).
    Answer(serde_json::Value),
    /// A shortcut, of which this is what is left to the shell.
    Shortcut(Performed),
    /// A surface the shell draws itself: the shell carries it out.
    Shell,
}

impl DesktopHandle {
    /// Leave what the desktop asks of its host in `asks`, which the host reads.
    pub fn set_asks(&self, asks: Rc<RefCell<Vec<DesktopAsk>>>) {
        self.shared.borrow_mut().asks = Some(asks);
    }

    /// Ask the host for `asked`.
    pub fn ask(&self, asked: DesktopAsk) {
        let asks = self.shared.borrow().asks.clone();
        if let Some(asks) = asks {
            asks.borrow_mut().push(asked);
        } else {
            tracing::warn!(?asked, "a desktop with no host to ask");
        }
        self.wake();
    }

    /// Carry out the chrome's verb `verb`.
    ///
    /// # Errors
    /// Why it could not, which the action that asked answers as a refusal.
    pub fn perform_verb(&self, verb: &ChromeEffect) -> Result<Carried, String> {
        if let Some(carried) = self
            .perform_workspace_verb(verb)
            .or_else(|| self.perform_strip_verb(verb))
            .or_else(|| self.perform_bar_verb(verb))
            .or_else(|| self.perform_shortcut_verb(verb))
        {
            return carried;
        }
        self.carried(verb)
    }

    /// What the desktop does to carry out `verb` itself, once its workspace, strip, bar and
    /// shortcut verbs have had it: the model's own commands, the workspaces it keeps, and what
    /// the shell draws over it.
    ///
    /// # Errors
    /// Why it could not, which the action that asked answers as a refusal.
    fn carried(&self, verb: &ChromeEffect) -> Result<Carried, String> {
        let carried = match verb {
            ChromeEffect::OpenApp { .. }
            | ChromeEffect::ShowApp { .. }
            | ChromeEffect::MoveTab { .. }
            | ChromeEffect::CloseWindow { .. }
            | ChromeEffect::SplitRight { .. }
            | ChromeEffect::NewGroup { .. }
            | ChromeEffect::SetWidth { .. }
            | ChromeEffect::Equalize { .. }
            | ChromeEffect::Maximize { .. }
            | ChromeEffect::Fullscreen { .. }
            | ChromeEffect::Float { .. }
            | ChromeEffect::Rename { .. }
            | ChromeEffect::ReopenClosed { .. }
            | ChromeEffect::ShareWindow { .. }
            | ChromeEffect::StopDesktopControl { .. }
            | ChromeEffect::SwitchWorkspace {
                workspace: Some(_), ..
            }
            | ChromeEffect::ShowStrip { .. }
            | ChromeEffect::Pan { .. }
            | ChromeEffect::Scroll { .. }
            | ChromeEffect::History { .. }
            | ChromeEffect::Activity { .. }
            | ChromeEffect::CloseActivity { .. }
            | ChromeEffect::Notifications { .. } => {
                let done = self.dispatch(verb.clone());
                if let Err(refusal) = &done {
                    self.acknowledge(refusal.clone());
                }
                done.map(|()| Carried::Done)?
            }
            ChromeEffect::SwitchWorkspace {
                delta: Some(delta), ..
            } => {
                self.step_workspace(i32::try_from(*delta).unwrap_or_default());
                Carried::Done
            }
            ChromeEffect::NewWorkspace {
                workspace,
                name,
                background,
            } => {
                self.new_workspace(
                    workspace.as_deref(),
                    name.as_deref(),
                    background.unwrap_or(false),
                )?;
                Carried::Done
            }
            ChromeEffect::BranchWorkspace { source, name } => {
                let branch = self.branch_workspace(source, name.as_deref())?;
                Carried::Answer(serde_json::Value::String(branch.to_string()))
            }
            ChromeEffect::RevealTopBar
            | ChromeEffect::Overview { .. }
            | ChromeEffect::About { .. }
            | ChromeEffect::Recents { .. }
            | ChromeEffect::QuickSettings
            | ChromeEffect::EditSelection { .. }
            | ChromeEffect::WorkspaceMenu
            | ChromeEffect::WindowMenu { .. }
            | ChromeEffect::ShowPerson { .. }
            | ChromeEffect::ShowSelf
            | ChromeEffect::TogglePeople
            | ChromeEffect::ShowStrips
            | ChromeEffect::SwitchWorkspace { .. } => Carried::Shell,
            // Carried out by the workspace, strip, bar and shortcut verbs above.
            ChromeEffect::MoveStrip { .. }
            | ChromeEffect::StepStrip { .. }
            | ChromeEffect::NewStrip { .. }
            | ChromeEffect::MoveToNewStrip { .. }
            | ChromeEffect::DeleteStrip { .. }
            | ChromeEffect::RenameInBar { .. }
            | ChromeEffect::CloseBarField { .. }
            | ChromeEffect::BarEdit { .. }
            | ChromeEffect::BarCommit { .. }
            | ChromeEffect::BarSearch { .. }
            | ChromeEffect::BarSearchStep { .. }
            | ChromeEffect::BarSearchClose { .. }
            | ChromeEffect::BarFind { .. }
            | ChromeEffect::BarSearchOption { .. }
            | ChromeEffect::BarSearchReplace { .. }
            | ChromeEffect::BarAction { .. }
            | ChromeEffect::BarSidebar { .. }
            | ChromeEffect::BarBack { .. }
            | ChromeEffect::BarForward { .. }
            | ChromeEffect::Shortcut { .. }
            | ChromeEffect::FixedShortcut { .. }
            | ChromeEffect::JoinWorkspace
            | ChromeEffect::OpenSettings { .. }
            | ChromeEffect::ShowInFiles { .. }
            | ChromeEffect::LeaveWorkspace { .. }
            | ChromeEffect::DeleteWorkspace { .. }
            | ChromeEffect::WorkspaceSettings => Carried::Done,
        };
        Ok(carried)
    }

    /// What the desktop does to the active workspace's strips: `None` for a verb of another kind.
    fn perform_strip_verb(&self, verb: &ChromeEffect) -> Option<Result<Carried, String>> {
        let done = match verb {
            ChromeEffect::StepStrip { steps } => {
                self.step_strip(isize::try_from(*steps).unwrap_or_default());
                Ok(())
            }
            // A strip made here keeps no name until the person gives it one: the shell names it by
            // its place, in the language of whoever reads it.
            ChromeEffect::NewStrip { name } => self
                .add_strip(name.clone().unwrap_or_default())
                .map(drop)
                .ok_or_else(|| t("strip-switcher-refused")),
            ChromeEffect::MoveToNewStrip { tab } => win(tab).map(|tab| self.move_to_new_strip(tab)),
            ChromeEffect::DeleteStrip { strip } => strip
                .trim()
                .parse()
                .map_err(|_| format!("{strip} is no strip"))
                .and_then(|strip| self.delete_strip(StripId(strip))),
            _ => return None,
        };
        Some(done.map(|()| Carried::Done))
    }

    /// What the desktop does with a window's bar (its name field, its location and its search):
    /// `None` for a verb of another kind.
    fn perform_bar_verb(&self, verb: &ChromeEffect) -> Option<Result<Carried, String>> {
        let (ChromeEffect::RenameInBar { tab }
        | ChromeEffect::CloseBarField { tab }
        | ChromeEffect::BarEdit { tab, .. }
        | ChromeEffect::BarCommit { tab, .. }
        | ChromeEffect::BarSearch { tab, .. }
        | ChromeEffect::BarSearchStep { tab, .. }
        | ChromeEffect::BarSearchClose { tab }
        | ChromeEffect::BarFind { tab, .. }
        | ChromeEffect::BarSearchOption { tab, .. }
        | ChromeEffect::BarSearchReplace { tab, .. }
        | ChromeEffect::BarAction { tab, .. }
        | ChromeEffect::BarSidebar { tab }
        | ChromeEffect::BarBack { tab }
        | ChromeEffect::BarForward { tab }) = verb
        else {
            return None;
        };
        let tab = match win(tab) {
            Ok(tab) => tab,
            Err(refusal) => return Some(Err(refusal)),
        };
        match verb {
            ChromeEffect::RenameInBar { .. } => self.rename_in_bar_now(tab),
            ChromeEffect::CloseBarField { .. } => self.close_bar_field(tab),
            ChromeEffect::BarEdit { text, .. } => {
                self.bar_event(tab, ToolbarEvent::Edit { text: text.clone() });
            }
            ChromeEffect::BarCommit { text, .. } => {
                self.bar_event(tab, ToolbarEvent::Commit { text: text.clone() });
                self.close_bar_field(tab);
            }
            ChromeEffect::BarSearch { query, .. } => {
                self.bar_event(
                    tab,
                    ToolbarEvent::Search {
                        query: query.clone(),
                    },
                );
            }
            ChromeEffect::BarSearchStep { forward, .. } => {
                self.bar_event(tab, ToolbarEvent::SearchStep { forward: *forward });
            }
            ChromeEffect::BarSearchClose { .. } => {
                self.bar_event(tab, ToolbarEvent::SearchClose);
                self.close_bar_field(tab);
            }
            ChromeEffect::BarFind { replace, .. } => self.open_bar_search(
                tab,
                if replace.unwrap_or(false) {
                    SearchOpening::Replace
                } else {
                    SearchOpening::Find
                },
            ),
            ChromeEffect::BarSearchOption { option, .. } => {
                // The app is the search, so what it offers and runs under is what the reading
                // said last; the option is chosen on that, and the app takes the result.
                let offer = self.bar_offer(tab).unwrap_or_default();
                let options = offer.options.choosing(option, offer.find);
                self.bar_event(tab, ToolbarEvent::SearchOptions { options });
            }
            ChromeEffect::BarSearchReplace { with, all, .. } => {
                self.bar_event(
                    tab,
                    ToolbarEvent::SearchReplace {
                        with: with.clone(),
                        all: *all,
                    },
                );
            }
            // The window's own History part is the window's History control, which its app
            // runs: the history of what the window shows.
            ChromeEffect::BarAction { id, .. } if id == ui::part_row::HISTORY => {
                self.bar_event(tab, ToolbarEvent::History);
            }
            ChromeEffect::BarAction { id, .. } => {
                self.bar_event(tab, ToolbarEvent::Action { id: id.clone() });
            }
            ChromeEffect::BarSidebar { .. } => self.bar_event(tab, ToolbarEvent::ToggleSidebar),
            ChromeEffect::BarBack { .. } => self.bar_event(tab, ToolbarEvent::Back),
            ChromeEffect::BarForward { .. } => self.bar_event(tab, ToolbarEvent::Forward),
            _ => return None,
        }
        Some(Ok(Carried::Done))
    }

    /// The shortcut a verb names, carried out: `None` for a verb of another kind.
    fn perform_shortcut_verb(&self, verb: &ChromeEffect) -> Option<Result<Carried, String>> {
        match verb {
            ChromeEffect::Shortcut { action } => {
                let Ok(action) = serde_json::from_value::<ShortcutAction>(
                    serde_json::Value::String(action.clone()),
                ) else {
                    return Some(Err(format!("no shortcut is called {action}")));
                };
                let performed = self.perform_shortcut(action);
                // Not the desktop's: the host carries it out, once.
                if performed == Performed::Session {
                    self.ask(DesktopAsk::Shortcut(action));
                }
                Some(Ok(Carried::Shortcut(performed)))
            }
            ChromeEffect::FixedShortcut { action } => {
                let Some(action) = FixedAction::from_id(action) else {
                    return Some(Err(format!("no fixed shortcut is called {action}")));
                };
                let performed = self.perform_fixed_shortcut(action);
                if performed == Performed::Session {
                    self.ask(DesktopAsk::FixedShortcut(action));
                }
                Some(Ok(Carried::Shortcut(performed)))
            }
            _ => None,
        }
    }

    /// What the desktop does to its workspaces and strips by address: `None` for a verb of another
    /// kind. A workspace or strip the call names that is not here refuses it, as every other verb
    /// is refused: the caller hears why, whoever made the call.
    fn perform_workspace_verb(&self, verb: &ChromeEffect) -> Option<Result<Carried, String>> {
        let report = |done: Result<(), String>| Some(done.map(|()| Carried::Done));
        match verb {
            ChromeEffect::Rename {
                strip: Some(strip),
                name,
                ..
            } => report(self.strip_named(strip).and_then(|strip| {
                self.edit_workspace(&DesktopCommand::RenameStrip {
                    strip: strip.0,
                    name: name.clone(),
                })
                .map(drop)
            })),
            ChromeEffect::Rename {
                workspace: Some(workspace),
                name,
                ..
            } => report(self.workspace_named(workspace).and_then(|workspace| {
                let active = self.read(|tree| tree.active);
                (active == workspace)
                    .then_some(())
                    .ok_or_else(|| "Workspace is no longer active".to_owned())?;
                self.edit_workspace(&DesktopCommand::RenameWorkspace { name: name.clone() })
                    .map(drop)
            })),
            ChromeEffect::MoveStrip { strip, before } => {
                report(self.strip_named(strip).and_then(|strip| {
                    let before = before
                        .as_deref()
                        .map(|before| self.strip_named(before))
                        .transpose()?;
                    self.edit_workspace(&DesktopCommand::MoveStrip {
                        strip: strip.0,
                        before: before.map(|before| before.0),
                    })
                    .map(drop)
                }))
            }
            ChromeEffect::JoinWorkspace => {
                self.ask(DesktopAsk::HostAction(JOIN_WORKSPACE.to_owned()));
                Some(Ok(Carried::Done))
            }
            ChromeEffect::OpenSettings { link } => {
                self.ask(DesktopAsk::OpenSettings(link.clone()));
                Some(Ok(Carried::Done))
            }
            ChromeEffect::ShowInFiles { path } => {
                self.ask(DesktopAsk::ShowInFiles(path.clone()));
                Some(Ok(Carried::Done))
            }
            ChromeEffect::LeaveWorkspace { workspace } => report(
                workspace
                    .as_deref()
                    .map_or(Ok(None), |id| self.workspace_named(id).map(Some))
                    .and_then(|id| self.leave_workspace(id)),
            ),
            ChromeEffect::DeleteWorkspace {
                workspace,
                confirmed,
            } => report(
                workspace
                    .as_deref()
                    .map_or(Ok(None), |id| self.workspace_named(id).map(Some))
                    .and_then(|id| self.delete_workspace(id, *confirmed)),
            ),
            ChromeEffect::WorkspaceSettings => {
                self.ask(DesktopAsk::HostAction(WORKSPACE_SETTINGS.to_owned()));
                Some(Ok(Carried::Done))
            }
            _ => None,
        }
    }

    /// Run a workspace or strip `command` on the active workspace as the model's command, once the
    /// rules allow it; a refusal is said at once. The strip it made, if any.
    pub fn ruled_command(&self, command: &DesktopCommand) -> Option<StripId> {
        let rules = self.shared.borrow().rules.clone();
        let applied = rules
            .as_ref()
            .map_or(Ok(()), |rules| rules.may(command))
            .and_then(|()| self.edit_workspace(command));
        match applied {
            Ok(made) => made,
            Err(refusal) => {
                self.acknowledge(refusal);
                None
            }
        }
    }

    /// Apply a strip or workspace edit through the desktop's one command path; the strip it made,
    /// if any.
    ///
    /// # Errors
    /// Why the model refused it.
    pub fn edit_workspace(&self, command: &DesktopCommand) -> Result<Option<StripId>, String> {
        let made = self.apply_command(command)?;
        if let DesktopCommand::RenameWorkspace { name } = command {
            // The workspace's name is its governance's, which every device and list of it reads:
            // the host writes it there, and it is projected back onto this shell.
            let workspace = self.read(|tree| tree.active_workspace().map(Workspace::id));
            if let Some(workspace) = workspace {
                self.ask(DesktopAsk::RenamedWorkspace {
                    workspace,
                    name: name.trim().to_owned(),
                });
            }
        }
        Ok(made)
    }

    /// The workspace `key` names: its id, or its name.
    ///
    /// # Errors
    /// When no workspace here is called that, in words for the person.
    pub fn workspace_named(&self, key: &str) -> Result<WorkspaceId, String> {
        let key = key.trim();
        self.read(|tree| {
            tree.workspaces
                .iter()
                .find(|workspace| workspace.name.eq_ignore_ascii_case(key))
                .or_else(|| {
                    // The id it is shared under, the same on every device.
                    WorkspaceId::parse(key).and_then(|id| {
                        tree.workspaces
                            .iter()
                            .find(|workspace| workspace.id() == id)
                    })
                })
                .map(Workspace::id)
        })
        .ok_or_else(|| t_args("desktop-no-workspace", &[("name", key.into())]))
    }

    /// The strip `key` names in the workspace the person is in: its id, or the name a person
    /// reads, which is a strip nobody named by where it stands ("Strip 1").
    ///
    /// # Errors
    /// When no strip there is called that, in words for the person.
    pub fn strip_named(&self, key: &str) -> Result<StripId, String> {
        let key = key.trim();
        self.read(|tree| {
            let workspace = tree.active_workspace()?;
            workspace
                .strips
                .iter()
                .enumerate()
                .find(|(at, strip)| names::strip_named(&strip.name, *at).eq_ignore_ascii_case(key))
                .map(|(_, strip)| strip)
                .or_else(|| {
                    key.parse::<u64>()
                        .ok()
                        .and_then(|id| workspace.strips.iter().find(|strip| strip.id.0 == id))
                })
                .map(|strip| strip.id)
        })
        .ok_or_else(|| t_args("desktop-no-strip", &[("name", key.into())]))
    }

    /// Leave the workspace `id` (the one the person is in when absent): struck from this device's
    /// desktop, the person going to the next one when it was the one they were in.
    ///
    /// # Errors
    /// Refuses leaving the only workspace, or one this device does not hold.
    pub fn leave_workspace(&self, id: Option<WorkspaceId>) -> Result<(), String> {
        if self.read(|tree| tree.workspaces.len()) <= 1 {
            return Err(t("desktop-only-workspace"));
        }
        let workspace = id.or_else(|| self.read(|tree| tree.active_workspace().map(Workspace::id)));
        let left = self.take_workspace_off(id)?;
        if let Some(workspace) = workspace {
            self.ask(DesktopAsk::LeftWorkspace {
                workspace,
                name: left,
            });
        }
        Ok(())
    }

    /// Delete the workspace `id` (the one the person is in when absent).
    ///
    /// Deleting takes everything in it, so it is asked first: the person answers in the host's own
    /// confirm ([`DesktopAsk::DeleteWorkspace`]), and only an answer that says so deletes.
    pub fn delete_workspace(
        &self,
        id: Option<WorkspaceId>,
        confirmed: Option<bool>,
    ) -> Result<(), String> {
        let here = id.or_else(|| self.read(|tree| tree.active_workspace().map(Workspace::id)));
        let id = here.ok_or_else(|| t("desktop-no-workspace-to-delete"))?;
        let rules = self.shared.borrow().rules.clone();
        match rules {
            Some(rules) => rules.may_delete_workspace(id)?,
            None => return Err(t("desktop-cannot-delete-workspace")),
        }
        let name = self
            .read(|tree| {
                tree.workspaces
                    .iter()
                    .find(|workspace| workspace.id() == id)
                    .map(|workspace| names::workspace(&workspace.name))
            })
            .ok_or_else(|| t("desktop-workspace-gone"))?;
        if confirmed != Some(true) {
            // The person answers first: nothing of it goes until they do.
            self.ask(DesktopAsk::DeleteWorkspace {
                workspace: id,
                name,
            });
            return Ok(());
        }
        let name = self.take_workspace_off(Some(id))?;
        // Whoever asked for it — the menu, the settings, an agent — the host hears of the deletion
        // the same way, from the desktop that made it.
        self.ask(DesktopAsk::DeletedWorkspace {
            workspace: id,
            name,
        });
        Ok(())
    }

    /// Take the workspace `id` (the one the person is in when absent) off this desktop, the person
    /// going to the next one along when it was the one they were in. Answers what it was called.
    fn take_workspace_off(&self, id: Option<WorkspaceId>) -> Result<String, String> {
        let mut tree = self.read(Clone::clone);
        let id = id.or_else(|| tree.active_workspace().map(Workspace::id));
        let id = id.ok_or_else(|| t("desktop-no-workspace-to-leave"))?;
        let left = tree
            .take_off(id)
            .ok_or_else(|| t("desktop-workspace-gone"))?;
        self.replace_tree(tree);
        Ok(left.name)
    }

    /// Put `workspace` after the others and, when `go` , go there, standing it on one empty strip:
    /// the row a window opens in before the workspace's own layout reaches this device. The
    /// layout's strips replace it when it arrives (the session's layout look leaves the start
    /// strip behind), and one a window was opened in before then is the person's and stays. A
    /// desktop that shows no workspace goes to the one it gets whatever `go` says: there is
    /// nowhere else to stay.
    fn open_workspace(&self, mut tree: Layout, mut workspace: Workspace, go: bool) {
        let id = workspace.id();
        let go = go || tree.active_workspace().is_none();
        let strip = Strip::new(StripId(self.mint_id()), "");
        let strip_id = strip.id;
        workspace.strips.push(strip);
        tree.active_strip.insert(id, strip_id);
        tree.workspaces.push(workspace);
        if go {
            tree.active = id;
        }
        self.replace_tree(tree);
    }

    /// Make a workspace after the others; with `join` , the workspace holding that id, joining it
    /// when this computer has none (a workspace that exists is a workspace that exists, so joining
    /// one is holding it, which needs no workspace of the person's own to make). A workspace made
    /// here is the host's to found at the device that keeps it; a shell that reaches no daemon
    /// makes none, and says why. In the `background` a workspace the list brings from another of
    /// the person's devices is put on the desktop while the person stays where they are.
    ///
    /// # Errors
    /// Why no workspace was made or joined, in words for the person.
    pub fn new_workspace(
        &self,
        join: Option<&str>,
        name: Option<&str>,
        background: bool,
    ) -> Result<(), String> {
        let rules = self.shared.borrow().rules.clone();
        let mut tree = self.read(Clone::clone);
        let workspace = if let Some(id) = join {
            let Some(joined) = WorkspaceId::parse(id) else {
                return Err(t("desktop-joined-workspace-unknown"));
            };
            if let Some(held) = tree.workspaces.iter().find(|held| held.id() == joined) {
                // Already held, here or from another device: go there rather than make a second
                // workspace of one workspace. In the background the person stays where they are,
                // and the tree is replaced all the same: a replaced tree is one the session reads
                // and writes its workspaces' records for again, and this workspace has just taken
                // this device in.
                if !background {
                    tree.active = held.id();
                }
                self.replace_tree(tree);
                return Ok(());
            }
            // A workspace that exists comes on this desktop once this device holds it: put on bare,
            // it would be a second workspace under its id.
            if let Some(rules) = rules.as_ref() {
                rules.may_open_workspace(joined)?;
            }
            Workspace::new(joined, workspace_names::made(name, &tree.workspaces))
        } else {
            if let Some(rules) = rules.as_ref() {
                rules.may_make_workspace()?;
            }
            Workspace::new(
                WorkspaceId::new(),
                workspace_names::made(name, &tree.workspaces),
            )
        };
        self.open_workspace(tree, workspace, !background);
        Ok(())
    }

    /// Branch the workspace `source` names into a new one called `name` (the source's name with
    /// "branch" when none is given): the new workspace's id is made here, and the host makes the
    /// workspace with what the source holds and puts it on the desktop once it does
    /// ([`DesktopAsk::BranchWorkspace`]), so nothing opens in it before its records are there.
    /// Answers the new workspace's id.
    fn branch_workspace(&self, source: &str, name: Option<&str>) -> Result<WorkspaceId, String> {
        let source = self.workspace_named(source)?;
        let rules = self.shared.borrow().rules.clone();
        if let Some(rules) = rules {
            rules.may_branch_workspace(source)?;
        }
        let tree = self.read(Clone::clone);
        let held = tree
            .workspaces
            .iter()
            .find(|held| held.id() == source)
            .ok_or_else(|| t("desktop-workspace-gone"))?;
        let asked = name.map(str::trim).filter(|name| !name.is_empty());
        let name = asked.map_or_else(
            || {
                t_args(
                    "desktop-branch-workspace-name",
                    &[("name", held.name.clone().into())],
                )
            },
            str::to_owned,
        );
        let name = workspace_names::made(Some(&name), &tree.workspaces);
        let workspace = WorkspaceId::new();
        self.ask(DesktopAsk::BranchWorkspace {
            source,
            workspace,
            name,
        });
        Ok(workspace)
    }
}

#[cfg(test)]
#[allow(
    clippy::expect_used,
    reason = "a failed expect in a test is its assertion"
)]
mod tests {
    use super::*;
    use crate::desktop::host::contract::DesktopRules;
    use crate::desktop::state::DesktopHandle;
    use tilo_desktop_model::IdMinter;
    use tilo_desktop_model::commands::DesktopCommand;

    /// A host whose answers refuse every change: a person who administers nothing where they sit.
    struct Refuses;

    impl DesktopRules for Refuses {
        fn may(&self, _command: &DesktopCommand) -> Result<(), String> {
            Err("Not yours to change".to_owned())
        }
    }

    /// Founding is not an act inside a workspace: a person whose every change is refused where
    /// they sit still founds a workspace of their own, and the new one brings nothing across — one
    /// empty strip, no windows, no members, no presence.
    #[test]
    fn a_person_who_administers_nothing_founds_a_workspace() {
        let mut minter = IdMinter::new(7);
        let tree = crate::desktop::seed_tree(
            &mut minter,
            tilo_desktop_model::WorkspaceId::new(),
            "Office",
            Vec::new(),
        );
        let desktop = DesktopHandle::new(tree, 7);
        desktop.set_rules(std::rc::Rc::new(Refuses));
        let carried = desktop
            .perform_verb(&ChromeEffect::NewWorkspace {
                workspace: None,
                name: Some("Mine".to_owned()),
                background: Some(false),
            })
            .expect("founding is admitted");
        assert_eq!(carried, Carried::Done);
        let tree = desktop.read(Clone::clone);
        assert_eq!(tree.workspaces.len(), 2, "a workspace of their own stands");
        let founded = tree
            .workspaces
            .iter()
            .find(|workspace| workspace.name == "Mine")
            .expect("the founded workspace is named by the name it was given");
        assert!(
            founded.strips.len() == 1
                && founded
                    .strips
                    .first()
                    .is_some_and(|strip| strip.window_groups.is_empty()),
            "nothing of the workspace they sit in moves across: {:?}",
            founded.strips
        );
        assert!(
            founded.members.is_empty() && founded.present.is_empty(),
            "no member and nobody present comes with it"
        );
        // The stub is live: the same desktop refuses a change made inside the workspace they sit
        // in, so founding is admitted although their other changes are not.
        assert!(
            desktop
                .ruled_command(&DesktopCommand::RenameWorkspace {
                    name: "Elsewhere".to_owned(),
                })
                .is_none(),
            "the same desktop refuses what the person does not administer"
        );
        assert_eq!(
            desktop.read(|tree| tree
                .active_workspace()
                .map(|workspace| workspace.name.clone())),
            Some("Mine".to_owned()),
            "the refused rename changed nothing"
        );
    }
}
