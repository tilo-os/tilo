//! The three refusals a control shows, captured as a person sees them at a phone's width: a
//! change they turned off themselves (with the link that opens the page they can turn it back
//! on), one the workspace's rules refused, naming its owner, and one a window that cannot read
//! the members says without a name.
//!
//! Asked for with `TILO_REFUSAL_SHOTS`: a relative directory is under the build's target
//! directory, where a remote builder hands it back.

use std::rc::Rc;

use collaboration::RouteSpec;
use tilo_action_policy::{Answer, Grant, Grantee, MemberAccess, Role, WorkspacePolicy};
use tilo_action_types::KindSet;
use tilolang_process::hosted::Spec;
use tilolang_process::testing::Bus;

use super::{Session, TASKS, Window};

const VIEWPORT: (u32, u32) = (390, 844);

/// Which refusal the window shows.
#[derive(Clone, Copy)]
enum Refused {
    /// The person turned it off in Permissions.
    Own,
    /// The workspace refuses it, and the window can name its owner.
    Members,
    /// The workspace refuses it, and the window cannot read the members.
    Fallback,
}

/// Ada's access in the workspace: an editor, or a viewer the workspace refuses changes to, and
/// for [`Refused::Own`] a Deny grant Ada set herself.
fn access(workspace: &str, refused: Refused) -> MemberAccess {
    let mut policy = WorkspacePolicy::new(workspace, "bob");
    match refused {
        Refused::Own => {
            policy.members.insert("ada".to_owned(), Role::Editor.into());
            let node = policy.node().app(TASKS);
            policy.grants.push(Grant::new(
                "ada-turned-it-off",
                Grantee::person("ada"),
                node,
                KindSet::ALL,
                Answer::Deny,
                Grantee::person("ada"),
            ));
        }
        Refused::Members | Refused::Fallback => {
            policy.members.insert("ada".to_owned(), Role::Viewer.into());
        }
    }
    MemberAccess::person(policy, "ada")
}

/// A Tasks window of the workspace Ada and Bob share, at a phone's width, showing `refused`.
fn session(refused: Refused) -> Session {
    let route = RouteSpec::app(TASKS, uuid::Uuid::new_v4());
    let workspace = route.cluster_id.to_string();
    let bus = Rc::new(Bus::default());
    if matches!(refused, Refused::Own | Refused::Members) {
        bus.member(ui::tilo_actions::MemberId::person("ada"), "Ada");
        bus.member(ui::tilo_actions::MemberId::person("bob"), "Bob");
    } else {
        // A window whose governance has not published the members reads none, and names none.
        bus.hold_members();
    }
    bus.grants_changed(&route, "ada", access(&workspace, refused));
    let spec = Spec::new(TASKS, workspace, 1, "ada").in_language("en-US");
    let mut session = Session::on_bus_window(&bus, &route, spec, |hosted| {
        Window::in_harness_sized(hosted, VIEWPORT)
    });
    session.settle();
    session
}

#[test]
fn shots() {
    let Some(dir) = std::env::var_os("TILO_REFUSAL_SHOTS") else {
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    let dir = match std::env::var_os("CARGO_TARGET_DIR") {
        Some(target) if dir.is_relative() => std::path::PathBuf::from(target).join(dir),
        _ => dir,
    };
    std::fs::create_dir_all(&dir).unwrap();
    let _settled = ui::motion::testing::settled();
    for shade in ["light", "dark"] {
        let theme = if shade == "light" {
            ui::Theme::light()
        } else {
            ui::Theme::dark()
        };
        for (name, refused) in [
            ("own", Refused::Own),
            ("members", Refused::Members),
            ("fallback", Refused::Fallback),
        ] {
            let mut session = session(refused);
            session.window.harness().set_theme(theme.clone());
            session.window.harness().resize(VIEWPORT).unwrap();
            session.settle();
            session
                .window
                .harness()
                .render_png(&dir.join(format!("refusal-{name}-{shade}.png")));
        }
    }
}
