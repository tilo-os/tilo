//! The desktop's half of a workspace's governance: the name, people and saved shortcuts the
//! shell's workspaces show, projected from the governance this device holds, and the shell the
//! grants are written into.

use tilo_desktop_model::{Workspace, WorkspaceId};
use tilo_session_client::membership::{self, Workspaces};

/// The shell's own workspaces, as a workspace's governance writes into them.
pub(crate) struct Session<'a>(pub(crate) &'a tilo_session_core::desktop::state::DesktopHandle);

impl Workspaces for Session<'_> {
    fn edit(
        &self,
        edit: &mut dyn FnMut(&mut [Workspace]) -> Result<bool, String>,
    ) -> Result<(), String> {
        let mut tree = self.0.read(Clone::clone);
        let changed = edit(&mut tree.workspaces)?;
        if changed {
            self.0.replace_tree(tree);
        }
        Ok(())
    }
}

/// What a change to a workspace is written through: the shell, the person making it, the
/// workspaces as the device's daemon keeps them, and where the loop takes in what the workspace
/// answered.
pub(crate) struct Governing<'a> {
    pub(crate) handle: &'a tilo_session_core::desktop::state::DesktopHandle,
    pub(crate) person: &'a str,
    pub(crate) view: Option<&'a std::sync::Arc<crate::workspace_view::WorkspaceView>>,
    pub(crate) landings: &'a crate::landing::Landings,
}

/// Why a change to a workspace this device does not hold is refused.
pub(crate) const NOT_HELD: &str = "this device does not hold the workspace";

/// Make `edit` to `workspace` as the person, where the workspace keeps it: the workspace's
/// governance first, signed with this device's key, so every member admits it as it admits every
/// change its people make, and the shell takes the change only once the workspace took it. A
/// change made before the workspace's governance arrived here, as it is just after the session
/// starts, waits for it off the session's loop; one to a workspace this device does not hold is
/// refused in words, and the shell stays as it was. `landed`
/// hears whether the change stands. Whether `edit` changed anything, or why it was refused at once.
pub(crate) fn govern(
    at: &Governing<'_>,
    workspace_id: WorkspaceId,
    edit: impl Fn(
        &mut Workspace,
        &str,
    ) -> Result<
        tilo_session_core::desktop::workspace_settings::PolicyEdit,
        tilo_action_policy::Refusal,
    > + 'static,
    landed: impl FnOnce(Result<(), String>) + 'static,
) -> Result<bool, tilo_action_policy::Refusal> {
    govern_for_launch(at, workspace_id, edit, landed, false)
}

/// A page engine's sandbox is fixed when its process starts. The workspace
/// can acknowledge a write before this device receives the updated list.
/// If a launch needs that list, wait off the UI thread for the exact grants.
pub(crate) fn govern_for_launch(
    at: &Governing<'_>,
    workspace_id: WorkspaceId,
    edit: impl Fn(
        &mut Workspace,
        &str,
    ) -> Result<
        tilo_session_core::desktop::workspace_settings::PolicyEdit,
        tilo_action_policy::Refusal,
    > + 'static,
    landed: impl FnOnce(Result<(), String>) + 'static,
    await_grants: bool,
) -> Result<bool, tilo_action_policy::Refusal> {
    let mut tree = at.handle.read(Clone::clone);
    let Some(workspace) = tree
        .workspaces
        .iter_mut()
        .find(|workspace| workspace.id() == workspace_id)
    else {
        return Ok(false);
    };
    let changed = edit(workspace, at.person)?;
    if changed.is_empty() {
        return Ok(false);
    }
    let Some(view) = at.view.cloned() else {
        landed(Err(NOT_HELD.to_owned()));
        return Ok(true);
    };
    let workspace = workspace.clone();
    let confirming = await_grants.then(|| view.clone());
    let written = crate::landing::off_loop(async move {
        held(&view, workspace_id).await?;
        let membership = crate::membership::Membership::of(&*view, workspace_id);
        let writes = membership.changes(&workspace, &changed);
        membership.write(&writes).await?;
        if await_grants {
            wait_for_grants(&view, workspace_id, &changed.sandbox_granted).await?;
        }
        Ok(())
    });
    let (handle, person) = (at.handle.clone(), at.person.to_owned());
    at.landings.then(written, move |written| {
        let written = written
            .unwrap_or_else(|| Err("the change was given up before the workspace answered".into()));
        if written.is_ok() {
            // The shell takes the change as it stands now, which moved while the workspace
            // answered.
            let mut tree = handle.read(Clone::clone);
            if let Some(workspace) = tree
                .workspaces
                .iter_mut()
                .find(|workspace| workspace.id() == workspace_id)
            {
                // Use the current published list, including subsequent revocations.
                // Replaying a grant here would assign a second id to it.
                let changed = if let Some(view) = confirming {
                    view.reading(workspace_id, |reading| reading.sandbox.clone())
                        .flatten()
                        .is_some_and(|listed| project_sandbox(workspace, listed))
                } else {
                    edit(workspace, &person).is_ok_and(|changed| !changed.is_empty())
                };
                if changed {
                    handle.replace_tree(tree);
                }
            }
        }
        landed(written);
    });
    Ok(true)
}

async fn wait_for_grants(
    view: &crate::workspace_view::WorkspaceView,
    workspace: WorkspaceId,
    ids: &[String],
) -> Result<(), String> {
    let confirmed = |view: &crate::workspace_view::WorkspaceView| {
        view.reading(workspace, |reading| {
            reading
                .sandbox
                .as_ref()
                .is_some_and(|listed| ids.iter().all(|id| listed.iter().any(|cap| &cap.id == id)))
        })
    };
    let settled = view.until(|view| confirmed(view) != Some(false));
    if tokio::time::timeout(std::time::Duration::from_secs(10), settled)
        .await
        .is_err()
    {
        return Err(crate::i18n::t("app-network-not-confirmed"));
    }
    match confirmed(view) {
        Some(true) => Ok(()),
        Some(false) => Err(crate::i18n::t("app-network-not-confirmed")),
        None => Err(NOT_HELD.to_owned()),
    }
}

impl crate::Shared {
    /// Who each workspace on the shell has in it and which shortcuts it saved, as the workspace's
    /// own governance here says: who it was shared with, in what part, when each was admitted, and
    /// its shortcuts as each saver's own device wrote them. The shell keeps no roster of its own —
    /// its workspaces carry the governance's people and shortcuts as a projection, which is what
    /// the People and Shortcuts surfaces, the broker, the trigger host and every other reader of
    /// them read.
    /// Nothing of a workspace's state reaches the shell but in the daemon's readings, so a
    /// revision of them that has not moved has nothing to show. A workspace the shell shows that
    /// it did not show before is projected all the same: what it holds was here before the shell
    /// showed it, as a workspace a person kept or one they just joined is.
    pub(crate) fn project_governance(&self) {
        let Some(view) = &self.view else {
            return;
        };
        let shown: Vec<WorkspaceId> = self
            .handle
            .read(|tree| tree.workspaces.iter().map(Workspace::id).collect());
        let fed = (view.revision(), shown);
        if self.membership_fed.borrow().as_ref() == Some(&fed) {
            return;
        }
        // Who can be found in each workspace, as its governance names them.
        self.search.set_members(
            fed.1
                .iter()
                .filter_map(|workspace| {
                    let workspace = workspace.to_string();
                    let people = view.people(&workspace).ok()?;
                    Some((workspace, people))
                })
                .collect(),
        );
        *self.membership_fed.borrow_mut() = Some(fed);
        let session = Session(&self.handle);
        let projected = session.edit(&mut |workspaces| {
            let mut changed = false;
            for workspace in workspaces {
                // The workspace's one name, which the shell keeps none of its own of.
                if let Some(name) = self.listed_name(workspace.id()) {
                    changed |= workspace.named_as(&name);
                }
                let Ok(policy) = view.policy(&workspace.id().to_string()) else {
                    // A workspace whose governance this device does not hold keeps the people
                    // and shortcuts the shell has of it.
                    continue;
                };
                changed |= membership::project(workspace, &policy);
                if let Ok(people) = view.people(&workspace.id().to_string()) {
                    changed |= membership::project_names(workspace, &people);
                }
                let Some((shortcuts, sandbox)) = view.reading(workspace.id(), |reading| {
                    (reading.shortcuts.clone(), reading.sandbox.clone())
                }) else {
                    continue;
                };
                if let Some(sandbox) = sandbox {
                    changed |= project_sandbox(workspace, sandbox);
                }
                // A shortcut deleted in the workspace is absent from what it holds, so the shell's
                // list is the workspace's, never the two merged.
                if workspace.shortcuts != shortcuts {
                    workspace.shortcuts = shortcuts;
                    changed = true;
                }
            }
            Ok(changed)
        });
        if let Err(reason) = projected {
            tracing::warn!(%reason, "the session's people were not projected");
        }
    }
}

/// What the workspace's governance lets its apps reach, on to the shell's `workspace`: an app one
/// member allowed starts on every member's device. A capability that lasts only while this
/// session does is this device's alone and stays; one the governance no longer holds was taken
/// back, so it goes. Whether the shell's workspace changed.
fn project_sandbox(
    workspace: &mut Workspace,
    mut listed: Vec<tilo_capabilities::CapOverride>,
) -> bool {
    listed.extend(
        workspace
            .sandbox
            .iter()
            .filter(|capability| !capability.is_durable())
            .cloned(),
    );
    listed.sort_by(|a, b| a.id.cmp(&b.id));
    let mut held = workspace.sandbox.clone();
    held.sort_by(|a, b| a.id.cmp(&b.id));
    if held == listed {
        return false;
    }
    workspace.sandbox = listed;
    true
}

#[cfg(test)]
#[path = "roles_tests.rs"]
pub(crate) mod tests;

/// Wait until `view` holds `workspace_id`'s governance: at once when it has arrived, and as soon as
/// it does when the session has just started. It is refused in words when the daemon lists the
/// person's workspaces without it, or when the view goes before it arrived. Nothing but those
/// decides it: while it waits, what the person asked stands as pending.
async fn held(
    view: &crate::workspace_view::WorkspaceView,
    workspace_id: WorkspaceId,
) -> Result<(), String> {
    let named = workspace_id.to_string();
    let decided = |view: &crate::workspace_view::WorkspaceView| {
        view.policy(&named).is_ok()
            || (view.listed_read()
                && !view.holds(workspace_id)
                && !view.listed().iter().any(|listed| listed.id == named))
    };
    view.until(decided).await;
    if view.policy(&named).is_ok() {
        Ok(())
    } else {
        Err(NOT_HELD.to_owned())
    }
}

#[cfg(test)]
mod waiting {
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::sync::{Arc, Mutex, mpsc};

    use runtime_collab::wire::shell::{LIST, WorkspaceReading, resource};
    use tilo_action_policy::{Grantee, WorkspacePolicy};
    use tilo_actions::remote::InvokeRequest;
    use tilo_capabilities::{Access, CapOverride, Scope};
    use tilo_desktop_model::Layout;
    use tilo_session_client::engine::ServiceAnswer;
    use tilo_session_client::workspace_view::{ShellAsks, WorkspaceView};
    use tilo_session_core::desktop::state::DesktopHandle;

    use super::*;

    /// The person: the workspace's owner, who may grant its apps what they reach.
    const PERSON: [u8; 32] = [3; 32];
    /// The site the grant lets the app reach.
    const HOST: &str = "speed.example";

    /// The device's daemon: each change it is asked is heard by the test, and taken.
    struct Daemon(Mutex<mpsc::Sender<String>>);

    impl ShellAsks for Daemon {
        fn account(
            &self,
            _: &str,
            _: &str,
            _: serde_json::Map<String, serde_json::Value>,
        ) -> ServiceAnswer {
            Box::pin(std::future::ready(Err(tilo_actions::ActionFailure {
                code: "refused".to_owned(),
                message: "nothing founds or joins here".to_owned(),
                details: None,
                retryable: false,
            })))
        }

        fn invoke(&self, _: Option<String>, request: InvokeRequest) -> ServiceAnswer {
            self.0
                .lock()
                .expect("the test hears its asks")
                .send(format!("{request:?}"))
                .expect("the test hears its asks");
            Box::pin(std::future::ready(Ok(serde_json::Value::Null)))
        }
    }

    /// A session whose shell shows the workspace `id` , owned by the person, beside a view of the
    /// device's daemon that has said nothing yet: what a session holds just after it starts. The
    /// daemon's asks come to the receiver.
    fn just_started(
        id: WorkspaceId,
    ) -> (DesktopHandle, Arc<WorkspaceView>, mpsc::Receiver<String>) {
        let mut workspace = Workspace::new(id, "Studio");
        workspace.policy = WorkspacePolicy::new(id.to_string(), hex::encode(PERSON));
        let handle = DesktopHandle::new(
            Layout {
                workspaces: vec![workspace],
                ..Layout::default()
            },
            1,
        );
        let (asked, asks) = mpsc::channel();
        let view = Arc::new(WorkspaceView::new(
            PERSON,
            [4; 32],
            Arc::new(Daemon(Mutex::new(asked))),
        ));
        (handle, view, asks)
    }

    /// The person grants an app the site it reaches, as an answer to its question does: what
    /// `landed` hears is kept in the cell it hands back.
    fn grant_reach(
        handle: &DesktopHandle,
        view: Option<&Arc<WorkspaceView>>,
        landings: &crate::landing::Landings,
        id: WorkspaceId,
    ) -> Rc<RefCell<Option<Result<(), String>>>> {
        let person = hex::encode(PERSON);
        let heard = Rc::new(RefCell::new(None));
        let at = Governing {
            handle,
            person: &person,
            view,
            landings,
        };
        let landed = {
            let heard = Rc::clone(&heard);
            move |landed| *heard.borrow_mut() = Some(landed)
        };
        let edit = |workspace: &mut Workspace, actor: &str| {
            tilo_capabilities::sandbox::grant_as_at(
                &workspace.policy,
                &mut workspace.sandbox,
                actor,
                CapOverride::grant(
                    Grantee::person(actor.to_owned()),
                    Scope::NetHost(HOST.to_owned()),
                    Access::Read,
                )
                .through("so.tilo.speed-test"),
                tilo_clock::unix_now(),
            )
        };
        assert!(
            matches!(govern(&at, id, edit, landed), Ok(true)),
            "the person may grant here"
        );
        heard
    }

    /// Whether the shell's workspace `id` grants the app [`HOST`].
    fn granted(handle: &DesktopHandle, id: WorkspaceId) -> bool {
        handle.read(|tree| {
            tree.workspaces
                .iter()
                .find(|workspace| workspace.id() == id)
                .is_some_and(|workspace| {
                    workspace
                        .sandbox
                        .iter()
                        .any(|cap| cap.scope == Scope::NetHost(HOST.to_owned()))
                })
        })
    }

    /// Land what the session's loop takes up until `heard` holds an answer, or the time a test may
    /// hang ran out.
    fn landed(
        landings: &crate::landing::Landings,
        heard: &RefCell<Option<Result<(), String>>>,
    ) -> Option<Result<(), String>> {
        let deadline = tilo_test_env::hang_deadline();
        while heard.borrow().is_none() && std::time::Instant::now() < deadline {
            landings.land();
            std::thread::yield_now();
        }
        heard.borrow().clone()
    }

    /// A grant made just after the session started, before the daemon said how the workspace
    /// stands, waits for its governance and is then written where the workspace keeps it: the
    /// shell takes it only once the workspace did, never on its own.
    #[test]
    fn a_grant_made_before_the_workspaces_policy_arrived_is_written_once_it_does() {
        let id = WorkspaceId::new();
        let (handle, view, asks) = just_started(id);
        let landings = crate::landing::Landings::new(Arc::new(|| {}));
        let heard = grant_reach(&handle, Some(&view), &landings, id);
        landings.land();
        assert!(
            heard.borrow().is_none() && !granted(&handle, id),
            "nothing stands before the workspace's governance arrived"
        );
        assert!(
            asks.try_recv().is_err(),
            "nothing is written before the workspace's governance arrived"
        );

        let standing = serde_json::to_string(&WorkspaceReading {
            id: id.to_string(),
            owner: Some(hex::encode(PERSON)),
            policy: Some(WorkspacePolicy::new(id.to_string(), hex::encode(PERSON))),
            ..WorkspaceReading::default()
        })
        .expect("a reading encodes");
        view.apply(&resource(&id.to_string()), Some(&standing))
            .expect("the daemon's reading applies");
        let written = asks
            .recv_timeout(tilo_test_env::hang_bound())
            .expect("the grant is written once the governance arrived");
        assert!(
            written.contains(HOST),
            "what is written is the grant: {written}"
        );
        assert_eq!(landed(&landings, &heard), Some(Ok(())));
        assert!(
            granted(&handle, id),
            "the shell takes what the workspace took"
        );
    }

    /// A host can acknowledge the edit while this device still sees the old
    /// sandbox. Another grant, even for the same host, is no acknowledgment.
    #[tokio::test]
    async fn a_launch_waits_for_its_network_grant_in_the_devices_reading() {
        use std::future::Future as _;
        use std::task::{Context, Waker};

        let id = WorkspaceId::new();
        let (_, view, _) = just_started(id);
        let publish = |sandbox| {
            let reading = WorkspaceReading {
                id: id.to_string(),
                owner: Some(hex::encode(PERSON)),
                policy: Some(WorkspacePolicy::new(id.to_string(), hex::encode(PERSON))),
                sandbox: Some(sandbox),
                ..WorkspaceReading::default()
            };
            let standing = serde_json::to_string(&reading).unwrap();
            view.apply(&resource(&id.to_string()), Some(&standing))
                .unwrap();
        };
        let mut grant = CapOverride::grant(
            Grantee::person(hex::encode(PERSON)),
            Scope::NetHost(HOST.to_owned()),
            Access::Read,
        )
        .through("so.tilo.browser");
        grant.id = "another-grant".to_owned();
        publish(Vec::new());
        let ids = ["approved".to_owned()];
        let mut waiting = Box::pin(wait_for_grants(&view, id, &ids));
        let mut context = Context::from_waker(Waker::noop());
        assert!(waiting.as_mut().poll(&mut context).is_pending());
        publish(vec![grant.clone()]);
        assert!(waiting.as_mut().poll(&mut context).is_pending());
        grant.id.clone_from(&ids[0]);
        publish(vec![grant]);
        assert_eq!(waiting.await, Ok(()));
        view.apply(&resource(&id.to_string()), None).unwrap();
        assert_eq!(
            wait_for_grants(&view, id, &ids).await,
            Err(NOT_HELD.to_owned())
        );
    }

    /// A grant to a workspace the daemon does not hold is refused in words the person reads, and
    /// the shell stays as it was: a session with no daemon at all holds no workspace, and one whose
    /// daemon lists the person's workspaces without it holds none of it either.
    #[test]
    fn a_grant_to_a_workspace_this_device_does_not_hold_is_refused_in_words() {
        let id = WorkspaceId::new();
        let (handle, view, asks) = just_started(id);
        let landings = crate::landing::Landings::new(Arc::new(|| {}));

        let heard = grant_reach(&handle, None, &landings, id);
        assert_eq!(landed(&landings, &heard), Some(Err(NOT_HELD.to_owned())));

        view.apply(LIST, Some("[]"))
            .expect("the daemon's list applies");
        let heard = grant_reach(&handle, Some(&view), &landings, id);
        assert_eq!(landed(&landings, &heard), Some(Err(NOT_HELD.to_owned())));
        assert!(!granted(&handle, id), "the shell stays as it was");
        assert!(asks.try_recv().is_err(), "nothing is written");
    }
}
