//! A statement the Database Client runs is any SQL, which can change the database file on the
//! device or a server's rows outside Tilo, and no undo takes it back: an agent admitted to make
//! undoable changes is asked before every action that starts one, while the person's own call
//! runs as before.

use tilo_action_policy::{Admission::*, agent_answers::Preset, *};
use tilo_member_types::Acting;

#[test]
fn a_contributing_agent_is_asked_before_it_runs_a_statement() {
    let app = include_str!("../../../../apps/tl/db-client/app.tl").to_owned();
    let source = tilolang::PackageSource::new(vec![("apps/tl/db-client/app.tl".to_owned(), app)]);
    let ids = include_str!("../../../../apps/tl/db-client/app.ids");
    let ids = tilolang::IdsLock::parse(ids).unwrap();
    let imports = tilolang_tilo::platform::platform_packages().unwrap();
    let meta = tilolang::compile_package_source(&source, &ids, &imports);
    let meta = meta.unwrap().meta;
    // Ada admitted her agent as a contributor: it reads and makes undoable changes unasked.
    let mut policy = WorkspacePolicy::new("w", "ada");
    let ada_gave = Grantee::person("ada");
    let grants = Preset::Contributor.grants("w", ("scout", "ada"), &ada_gave);
    policy.grants.extend(grants);
    let node = TreePath::workspace("w").app("so.tilo.db-client".to_owned());
    let admitted = |acting: &Acting, name: &str| {
        let action = meta.actions.iter().find(|a| a.name == name).unwrap();
        let invocation = Invocation {
            node: &node,
            kind: action.class.into(),
            privileged: false,
            attended: false,
            resource: None,
            ceiling: None,
        };
        let authority = Authority::of_acting(acting, &policy, &[]);
        let (asker, cx) = (acting.asker(true), Context::at_secs(1));
        let (admission, _) = admit_invocation(&authority, asker, invocation, &cx).unwrap();
        admission
    };
    let (scout, ada) = (Acting::agent("scout", "ada"), Acting::person("ada"));
    // The admission is real: what changes only the window's own records runs unasked.
    assert_eq!(admitted(&scout, "dismiss_run"), Runs);
    let starts = "start_statement run confirm_run run_query rerun begin_transaction \
                  commit_transaction rollback_transaction";
    for name in starts.split_whitespace() {
        let pair = (admitted(&scout, name), admitted(&ada, name));
        assert_eq!(pair, (AsksFirst, Runs), "{name}");
    }
}
