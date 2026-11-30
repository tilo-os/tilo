//! A package the device's providers publish for an app is offered where the app runs: a caller
//! naming one of its actions on the app reaches the provider that answers it, as the app's own
//! code does, and is answered with what the provider says.

use super::*;

use tilo_actions::remote::{InvocationReceipt, ReceiptStatus, RemoteActionMessage};
use tilo_actions::{ActionOutput, InvocationId, InvocationUpdate};

/// The package a provider of the device publishes, and the app that uses it.
const PACKAGE: &str = "test.models";
const APP: &str = "test.assist";

const ASSIST: &str = r#"app test.assist "Assist"

use test.models as models

type Note {
    text: Text
}

root Note

default view note for Note

view note(n: Note) {
    text("{n.text}")
}
"#;

/// The provider's package: one resource, `models`, whose `add-provider` it answers.
fn package() -> tilo_actions::remote::ProvidedPackage {
    let mut models = tilo_actions::ResourceSpec::new("models", "models", "Model providers");
    models.app_id = Some(PACKAGE.to_owned());
    let models = models.with_action(tilo_actions::ActionSpec::typed_operation(
        "add-provider",
        "Add provider",
        "",
        tilo_actions::OperationKind::Effect,
        "models/add-provider",
        vec![tilo_actions::ActionParam::optional_owned(
            "name".to_owned(),
            tilo_actions::ParamType::Text,
            "Name".to_owned(),
        )],
        |_| tilo_actions::EncodedAction {
            type_id: "models/add-provider".to_owned(),
            payload: Vec::new(),
        },
    ));
    tilo_actions::remote::ProvidedPackage::of(&[models]).expect("the package names its app")
}

fn bundle(package: &tilo_actions::remote::ProvidedPackage) -> Bundle {
    let (meta, _) = tilolang_tilo::catalogue::provided(package);
    let app = compile(
        ASSIST,
        &tilolang::IdsLock::new(),
        std::slice::from_ref(&meta),
    )
    .unwrap_or_else(|diagnostics| panic!("the app compiles: {diagnostics:#?}"));
    Bundle::new(&app, &[])
}

#[test]
fn a_call_of_a_provided_packages_action_reaches_its_provider() {
    let route = RouteSpec::app(APP, uuid::Uuid::new_v4());
    let mut host = TilolangProcess::new(wake());
    let package = package();
    let mut attributes = spec(1, "ada", &route).showing(Shows::Nothing);
    attributes.provided = vec![package.clone()];
    let workspace = attributes.workspace.clone();
    let (mut window, sent, inbox) = instance_on(
        &mut host,
        attributes,
        bundle(&package),
        &route,
        Rc::default(),
        &Rc::default(),
    );
    settle(&mut host, &mut window);

    let served = InvocationId::new();
    inbox.borrow_mut().push_back(CollabEvent::Invocation {
        role: None,
        id: 31,
        invocation: served,
        resource: "models".to_owned(),
        action: "add-provider".to_owned(),
        argument: tilo_actions::remote::InvokeArgument::Json(
            serde_json::json!({"name": "Copilot"})
                .as_object()
                .cloned()
                .unwrap(),
        )
        .to_slot(),
        actor: tilo_actions::Actor::Member(tilolang_tilo::runtime::ids::MemberId::person("ada")),
        context: None,
    });
    settle(&mut host, &mut window);

    let handed: Vec<tilo_actions::remote::InvokeRequest> = sent
        .borrow()
        .iter()
        .filter_map(|request| match request {
            CollabRequest::RemoteAction {
                message: RemoteActionMessage::Invoke(request),
                ..
            } if request.on_behalf_of == Some(served) => Some(request.clone()),
            _ => None,
        })
        .collect();
    let [call] = handed.as_slice() else {
        panic!("the call is handed to the package's provider once: {handed:#?}");
    };
    assert_eq!(
        call.target,
        tilo_actions::remote::application_action_target(
            &workspace,
            PACKAGE,
            "models",
            "add-provider"
        ),
        "it goes to the provider of the package, at its own address"
    );
    assert_eq!(
        call.argument,
        tilo_actions::remote::InvokeArgument::Json(
            serde_json::json!({"name": "Copilot"})
                .as_object()
                .cloned()
                .unwrap()
        ),
        "with the caller's arguments"
    );

    inbox.borrow_mut().push_back(CollabEvent::RemoteAction {
        message: RemoteActionMessage::Receipt(InvocationReceipt {
            invocation: call.invocation,
            status: ReceiptStatus::Completed {
                output: ActionOutput {
                    value: Some(serde_json::json!("added")),
                    resources: Vec::new(),
                },
            },
        }),
    });
    settle(&mut host, &mut window);
    let answer = sent
        .borrow()
        .iter()
        .rev()
        .find_map(|request| match request {
            CollabRequest::UpdateInvocation { id: 31, update } => Some(update.clone()),
            _ => None,
        });
    match answer {
        Some(InvocationUpdate::Succeeded { invocation, output }) => {
            assert_eq!(invocation, served);
            assert_eq!(
                output.value,
                Some(serde_json::json!("added")),
                "the provider's answer"
            );
        }
        other => panic!("the caller is answered with the provider's answer: {other:?}"),
    }
}

/// A window the session binds offers the provided package's actions in the surface it publishes:
/// the catalogue the broker holds after every delta lists `add-provider` on the package's `models`
/// resource, so a caller naming it finds the row that hands the call to the provider.
#[test]
fn a_bound_window_offers_a_provided_packages_actions() {
    let route = RouteSpec::app(APP, uuid::Uuid::new_v4());
    let mut host = TilolangProcess::new(wake());
    let package = package();
    let mut attributes = spec(1, "ada", &route).showing(Shows::View);
    attributes.provided = vec![package.clone()];
    let (mut window, sent, _inbox) = instance_on(
        &mut host,
        attributes,
        bundle(&package),
        &route,
        Rc::default(),
        &Rc::default(),
    );
    settle(&mut host, &mut window);
    let mut table = collaboration::SurfaceTable::default();
    for request in sent.borrow().iter() {
        if let CollabRequest::PublishActionSurface { delta, .. } = request {
            table.apply(delta).expect("the broker takes every delta");
        }
    }
    let offered: Vec<(String, String)> = table
        .actions()
        .into_iter()
        .map(|action| (action.address.resource, action.address.action))
        .collect();
    assert!(
        offered
            .iter()
            .any(|(resource, action)| resource == "models" && action == "add-provider"),
        "the window offers the provider's action: {offered:?}"
    );
}
