//! A connection program's calls, as the broker takes them on the line its device handed it: as
//! the holder through the app while what the device attests holds, and refused in words at the
//! next call once anything of it does not.

use std::sync::{Arc, Mutex};

use ed25519_dalek::SigningKey;
use tilo_action_policy::Delegation;
use tilo_actions::remote::launch_attestation::{
    LaunchStatement, Lines, OpenLine, ShippedRuntime, SignedLaunch,
};
use tilo_actions::remote::{
    ActionCallError, ActionProvider, Caller, InvokeArgument, InvokeRequest, RemoteActionTarget,
};
use tilo_user_identity::{DeviceCapabilities, DeviceCert, sign_device_cert};

use super::super::AppBrokerState;
use super::LaunchSources;

const WORKSPACE: &str = "6f1d2c3b-4a59-4e7f-8a1b-2c3d4e5f6a7b";
const APP: &str = "so.tilo.discord";
const PACKAGE: [u8; 32] = [3; 32];

fn bun() -> ShippedRuntime {
    ShippedRuntime {
        path: "/usr/lib/tilo-runtime/1.4.5+bun".into(),
        sha256: [9; 32],
    }
}

/// What the test's device holds: the release the workspace installed, the files of its copy of
/// it, the interpreters it accepts with the files each holds, and the lines it handed.
struct Device {
    installed: Mutex<Option<[u8; 32]>>,
    files: Mutex<Vec<&'static str>>,
    runtimes: Mutex<Vec<ShippedRuntime>>,
    /// Each bundle's files the device holds, by the bundle's path.
    runtime_files: Mutex<Vec<(&'static str, &'static str)>>,
    lines: Lines,
}

impl LaunchSources for Device {
    fn installed_package(&self, workspace: &str, app: &str) -> Option<[u8; 32]> {
        (workspace == WORKSPACE && app == APP)
            .then(|| *self.installed.lock().unwrap())
            .flatten()
    }

    fn holds(
        &self,
        app: &str,
        package: &[u8; 32],
        entry: &str,
        runtime: Option<&ShippedRuntime>,
    ) -> bool {
        app == APP
            && *package == PACKAGE
            && (self.files.lock().unwrap().contains(&entry)
                || runtime.is_some_and(|runtime| {
                    self.runtime_files
                        .lock()
                        .unwrap()
                        .iter()
                        .any(|(bundle, file)| *bundle == runtime.path && *file == entry)
                }))
    }

    fn runtimes(&self) -> Vec<ShippedRuntime> {
        self.runtimes.lock().unwrap().clone()
    }

    fn lines(&self) -> &Lines {
        &self.lines
    }
}

/// A person's root and one device of theirs.
fn person(seed: u8) -> (SigningKey, DeviceCert) {
    let root = SigningKey::from_bytes(&[seed; 32]);
    let key = SigningKey::from_bytes(&[seed.wrapping_add(100); 32]);
    let mut cert = DeviceCert {
        user_public_key: root.verifying_key().to_bytes(),
        device_public_key: key.verifying_key().to_bytes(),
        device_label: "laptop".into(),
        capabilities: DeviceCapabilities::primary(),
        issued_at_ns: 1,
        expires_at_ns: None,
        signature: [0; 64],
        issuer: None,
    };
    sign_device_cert(&mut cert, &root).unwrap();
    (key, cert)
}

struct Held {
    state: Arc<AppBrokerState>,
    tree: crate::test_support::WorkspaceTreeHandle,
    device: Arc<Device>,
    holder: String,
    key: SigningKey,
    cert: DeviceCert,
}

/// A workspace whose owner delegated Discord's connection to its program, on a device that
/// installed the release the workspace runs.
fn held() -> Held {
    let (key, cert) = person(1);
    let holder = hex::encode(cert.user_public_key);
    let id = crate::test_support::WorkspaceId::parse(WORKSPACE).unwrap();
    let mut workspace = crate::test_support::Workspace::new(id, "Held");
    workspace.policy.set_owner(holder.clone());
    workspace.policy.delegations.insert(Delegation {
        holder: holder.clone(),
        app: APP.into(),
        connection: tilo_action_policy::roles::connection_id(APP),
    });
    let mut tree = crate::test_support::WorkspaceTree::default();
    tree.workspaces.push(workspace);
    let tree = tree.shared();
    let state = AppBrokerState::test_state_only(Some(tree.authority()), tree.services());
    let device = Arc::new(Device {
        installed: Mutex::new(Some(PACKAGE)),
        files: Mutex::new(vec!["main.js"]),
        runtimes: Mutex::new(vec![bun()]),
        runtime_files: Mutex::new(Vec::new()),
        lines: Lines::default(),
    });
    state.check_launches_with(Arc::clone(&device) as Arc<dyn LaunchSources>);
    Held {
        state,
        tree,
        device,
        holder,
        key,
        cert,
    }
}

impl Held {
    /// What the holder's device attests for a launch on `line`, changed by `change`.
    fn attested(&self, line: &OpenLine, change: impl FnOnce(&mut LaunchStatement)) -> SignedLaunch {
        let mut statement = LaunchStatement {
            workspace: WORKSPACE.into(),
            app: APP.into(),
            package: PACKAGE,
            entry: "main.js".into(),
            runtime: Some(bun()),
            holder: self.holder.clone(),
            connection: tilo_action_policy::roles::connection_id(APP),
            line: line.nonce(),
            issued_at_ns: tilo_clock::unix_now_ns(),
            signer: [0; 32],
        };
        change(&mut statement);
        tilo_server_protocol::launch::sign_launch_now(statement, &self.cert, &self.key).unwrap()
    }

    /// The program's caller, as the daemon hands it the call on `line`.
    fn program(&self, launch: SignedLaunch, line: OpenLine) -> Caller {
        Caller::launched(APP)
            .acting_for(self.holder.as_str())
            .in_workspace(WORKSPACE)
            .attested(launch, line)
    }

    /// A program started on a line of its own, as its device attests it.
    fn started(&self, change: impl FnOnce(&mut LaunchStatement)) -> (Caller, OpenLine) {
        let line = self.device.lines.open();
        let launch = self.attested(&line, change);
        (self.program(launch, line.clone()), line)
    }

    /// Why the broker refuses `caller`'s next call for what its device attests, in its words:
    /// `None` where it takes it.
    fn call(&self, caller: &Caller) -> Option<String> {
        let request = InvokeRequest {
            asks: false,
            invocation: tilo_actions::InvocationId::new(),
            target: RemoteActionTarget {
                provider: APP.into(),
                address: tilo_actions::ActionAddress::new("channel:1", "send"),
            },
            argument: InvokeArgument::Text("hello".into()),
            context: None,
            confirmation: None,
            revision: None,
            on_behalf_of: None,
            wait_ms: None,
            appearance: None,
            signed: None,
        };
        let refused = self.state.held_launch(caller).err();
        let through = crate::collab_broker::AppCalls(Arc::clone(&self.state))
            .invoke(caller, request)
            .wait_timeout(std::time::Duration::from_millis(200))
            .ok()
            .flatten();
        match (refused, through) {
            (None, Some(Err(ActionCallError::Refused { reason })))
                if reason.contains("program") || reason.contains("connection") =>
            {
                Some(format!(
                    "the gate let it through, the call refused it: {reason}"
                ))
            }
            (None, _) => None,
            (
                Some(ActionCallError::Refused { reason }),
                Some(Err(ActionCallError::Refused { reason: said })),
            ) => {
                assert_eq!(said, reason, "the call is refused as the gate refuses it");
                Some(reason)
            }
            (Some(other), answer) => panic!("refused as {other:?}, answered {answer:?}"),
        }
    }

    /// Take the delegation back, as the holder or whoever may revoke it does.
    fn revoke(&self) {
        let mut tree = self.tree.write();
        tree.workspaces[0].policy.delegations.clear();
    }
}

fn refused(answer: Option<String>, words: &str) {
    match answer {
        Some(reason) => assert!(reason.contains(words), "refused in other words: {reason}"),
        None => panic!("taken, where it is refused for {words}"),
    }
}

tilo_test_env::scenario! {
    fn a_connection_program_is_taken_only_while_what_its_device_attests_holds;

    phase the_holders_program_is_taken_on_its_line;
    {
        let held = held();
        let (program, _line) = held.started(|_| {});
        assert_eq!(held.call(&program), None);
    }

    phase the_holders_program_is_evidenced_by_the_holders_device;
    {
        // What its call is owned by: the certificate of the device that attests it, the holder's,
        // and for the app by itself, nothing.
        let held = held();
        let (program, _line) = held.started(|_| {});
        let certificate = held.state.held_launch_by(&program).unwrap().expect("the holder's device");
        assert_eq!(certificate.user_public_key, held.cert.user_public_key);
        assert_eq!(certificate.device_public_key, held.cert.device_public_key);
        let itself = Caller::launched(APP).in_workspace(WORKSPACE);
        assert!(held.state.held_launch_by(&itself).unwrap().is_none());
    }

    phase what_the_holders_program_does_is_the_apps_for_the_holder;
    {
        // Its invocation is owned by the app acting for the holder, from the device that signed
        // the launch: never the holder pressing on that device, whose owner names no app.
        let held = held();
        let (program, _line) = held.started(|_| {});
        let owner = held
            .state
            .host_action_owner(&program, None, WORKSPACE, tilo_actions::InvocationId::new())
            .expect("the holder's program is admitted");
        assert_eq!(
            owner,
            tilo_invocation_journal::InvocationOwner::ConnectionProgram {
                root: held.cert.user_public_key,
                device: held.cert.device_public_key,
                app: APP.into(),
            }
        );
        // The admission evidence the invocation's history keeps names the app as well.
        assert_eq!(
            owner.verified_actor(),
            Some(tilo_invocation_journal::action_evidence::VerifiedActor::ConnectionProgram {
                root: held.cert.user_public_key,
                device: held.cert.device_public_key,
                app: APP.into(),
            })
        );
        // And what the action writes says it is Discord's program acting for its holder, where a
        // press in Discord's window says only that the holder acted in it.
        let actor = super::super::BrokerActor::for_caller(&program);
        let context = super::super::invoker::host_set_invoker(None, None, &actor, Some(&program), None)
            .unwrap();
        let context = super::super::invoker::holding_connection(context, (&actor, Some(&program)), APP);
        let invoker = context.and_then(|context| context.invoker).expect("an invoker");
        assert!(invoker.holds_connection);
        assert_eq!(invoker.acting.app.as_ref().map(ToString::to_string).as_deref(), Some(APP));
        let pressed = Caller::launched(APP).acting_for(held.holder.as_str()).in_workspace(WORKSPACE);
        let actor = super::super::BrokerActor::for_caller(&pressed);
        let context = super::super::invoker::host_set_invoker(None, None, &actor, Some(&pressed), None)
            .unwrap();
        let context = super::super::invoker::holding_connection(context, (&actor, Some(&pressed)), APP);
        assert!(!context.and_then(|context| context.invoker).expect("an invoker").holds_connection);
    }

    phase another_persons_call_on_the_holders_launch_is_not_permitted;
    {
        // The launch the holder's device attests is no evidence of anyone else.
        let held = held();
        let line = held.device.lines.open();
        let launch = held.attested(&line, |_| {});
        let bob = hex::encode(person(2).1.user_public_key);
        let posing = Caller::launched(APP)
            .acting_for(bob.as_str())
            .in_workspace(WORKSPACE)
            .attested(launch, line);
        assert_eq!(
            held.state
                .host_action_owner(&posing, None, WORKSPACE, tilo_actions::InvocationId::new()),
            Err(ActionCallError::NotPermitted)
        );
    }

    phase a_revoked_delegation_is_refused_at_admission;
    {
        let held = held();
        let (program, _line) = held.started(|_| {});
        held.revoke();
        match held
            .state
            .host_action_owner(&program, None, WORKSPACE, tilo_actions::InvocationId::new())
        {
            Err(ActionCallError::Refused { reason }) => {
                assert!(reason.contains("nobody holds this connection"), "{reason}");
            }
            other => panic!("admitted after the delegation was taken back: {other:?}"),
        }
    }

    phase a_revoked_delegation_is_refused_at_the_next_call;
    {
        let held = held();
        let (program, _line) = held.started(|_| {});
        assert_eq!(held.call(&program), None);
        held.revoke();
        refused(held.call(&program), "nobody holds this connection");
    }

    phase a_program_whose_connection_ended_is_refused;
    {
        let held = held();
        let (program, line) = held.started(|_| {});
        assert_eq!(held.call(&program), None);
        held.device.lines.close(line.nonce());
        refused(held.call(&program), "line to the computer that started it is closed");
    }

    phase an_uninstalled_app_is_refused;
    {
        let held = held();
        let (program, _line) = held.started(|_| {});
        *held.device.installed.lock().unwrap() = None;
        refused(held.call(&program), "is not installed in this workspace any more");
    }

    phase another_image_is_refused;
    {
        let held = held();
        let (program, _line) = held.started(|statement| statement.package = [4; 32]);
        refused(held.call(&program), "not the version of the app this workspace installed");
        let (program, _line) = held.started(|_| {});
        *held.device.installed.lock().unwrap() = Some([4; 32]);
        refused(held.call(&program), "not the version of the app this workspace installed");
    }

    phase a_modified_package_file_is_refused;
    {
        let held = held();
        let (program, _line) = held.started(|_| {});
        held.device.files.lock().unwrap().clear();
        refused(held.call(&program), "not inside its package");
    }

    phase an_entry_outside_the_package_is_refused;
    {
        let held = held();
        for entry in ["../../usr/bin/sh", "/tmp/main.js"] {
            let (program, _line) = held.started(|statement| statement.entry = entry.into());
            refused(held.call(&program), "not inside its package");
        }
    }

    phase a_runtimes_own_program_is_held_by_its_bundle;
    {
        // A tilolang app's process is its runtime's own binary: the package carries no such file,
        // the interpreter's bundle does, and the statement names that interpreter.
        let held = held();
        const BUNDLE: &str = "/usr/lib/tilo/runtimes/tilolang/0.1.0+tilolang";
        let tilolang = ShippedRuntime { path: BUNDLE.into(), sha256: [11; 32] };
        held.device.runtimes.lock().unwrap().push(tilolang.clone());
        held.device.runtime_files.lock().unwrap().push((BUNDLE, "bin/tilolang-process"));
        let (program, _line) = held.started(|statement| {
            statement.entry = "bin/tilolang-process".into();
            statement.runtime = Some(tilolang);
        });
        assert_eq!(held.call(&program), None, "the runtime's own binary is held by its bundle");

        // A file the named interpreter does not hold is no program it runs.
        let (program, _line) = held.started(|statement| {
            statement.entry = "bin/other".into();
            statement.runtime = Some(ShippedRuntime { path: BUNDLE.into(), sha256: [11; 32] });
        });
        refused(held.call(&program), "not inside its package");
    }

    phase another_interpreter_is_refused;
    {
        let held = held();
        let (program, _line) = held.started(|statement| {
            statement.runtime = Some(ShippedRuntime { path: "/home/ada/.bun/bin/bun".into(), sha256: [9; 32] });
        });
        refused(held.call(&program), "interpreter this system does not ship");
        let (program, _line) = held.started(|statement| {
            statement.runtime = Some(ShippedRuntime { sha256: [8; 32], ..bun() });
        });
        refused(held.call(&program), "interpreter this system does not ship");
    }

    phase another_devices_host_cannot_attest_for_the_holder;
    {
        let mut held = held();
        let (bobs_key, bobs_cert) = person(2);
        held.key = bobs_key;
        held.cert = bobs_cert;
        let (program, _line) = held.started(|_| {});
        refused(held.call(&program), "not one of the person's who holds the connection");
    }

    phase the_same_attestation_on_another_line_is_refused;
    {
        let held = held();
        let line = held.device.lines.open();
        let launch = held.attested(&line, |_| {});
        assert_eq!(held.call(&held.program(launch.clone(), line)), None);
        let other = held.device.lines.open();
        refused(
            held.call(&held.program(launch.clone(), other)),
            "for another line than the one it called on",
        );
        let elsewhere = Lines::default().open();
        refused(
            held.call(&held.program(launch, elsewhere)),
            "line to the computer that started it is closed",
        );
    }
}
