//! The Assistant's window before the workspace has a model: it offers what the host that keeps
//! the providers lists, however late that list reaches the window, and leaves the setup behind
//! once a provider has its key.

use super::{Session, readings};

const ASSISTANT: &str = "so.tilo.assistant";

/// The providers' listing with one provider a person may add with a key, and none set up.
fn presets() -> serde_json::Value {
    serde_json::json!({
        "providers": [],
        "presets": [{
            "preset": "openai",
            "name": "OpenAI",
            "description": "GPT models",
            "protocol": "open-ai-compatible",
        }],
    })
}

/// The listing once a provider has its key, as the host lists it: it leaves out the flags that
/// are off (`signsIn`, for a provider reached with a key).
fn keyed() -> serde_json::Value {
    serde_json::json!({
        "providers": [{
            "id": "fake",
            "name": "Fake",
            "protocol": "open-ai-compatible",
            "endpoint": "http://127.0.0.1:1/v1",
            "configured": true,
            "enabled": true,
            "models": [],
        }],
        "presets": [],
    })
}

#[test]
fn the_setup_follows_the_providers_the_host_lists_after_the_window_opened() {
    let platform = readings::platform();
    let mut session = Session::new(ASSISTANT, "ada");
    assert!(
        session
            .window
            .node_named("Connect your assistant")
            .is_some(),
        "the window asks for a model"
    );
    assert!(
        session
            .window
            .node_named("Other provider or API key")
            .is_none(),
        "no key is offered before the listing names a provider"
    );

    platform.models(&presets());
    session.settle();
    assert!(
        session
            .window
            .node_named("Other provider or API key")
            .is_some(),
        "the listing that came after the window opened offers its providers"
    );

    // Adding the presets must leave every provider reachable on the
    // first screen, including when the setup is vertically centred.
    for name in ["ChatGPT", "GitHub Copilot", "Claude", "Gemini"] {
        let (_, node) = session.window.node_named(name).expect("provider");
        let bounds = node.bounds().expect("laid out provider");
        assert!(
            bounds.y0 >= 0.0 && bounds.y1 <= f64::from(super::VIEWPORT.1) && bounds.y1 > bounds.y0,
            "{name} outside the viewport: {bounds:?}"
        );
    }

    platform.models(&keyed());
    session.settle();
    assert!(
        session
            .window
            .node_named("Connect your assistant")
            .is_none(),
        "a workspace with a model is past choosing one"
    );
    // A model set up elsewhere leaves the assistant for the person to make: the window offers
    // it, and makes nothing on its own.
    assert!(
        session.window.node_named("Set up the assistant").is_some(),
        "the window offers to make the assistant"
    );
}

/// Signing in from the Assistant's window asks the provider that keeps the workspace's models,
/// through the device's dispatch, naming the person's press: the press is what makes the call
/// theirs there, so the models are chosen by the person and never by the app alone.
#[test]
fn signing_in_asks_the_models_provider_naming_the_persons_press() {
    use collaboration::{CollabRequest, RouteSpec};
    use ui::tilo_actions::remote::RemoteActionMessage;

    let platform = readings::platform();
    let route = RouteSpec::app(ASSISTANT, uuid::Uuid::new_v4());
    let mut spec =
        tilolang_process::hosted::Spec::new(ASSISTANT, route.cluster_id.to_string(), 1, "ada")
            .in_language("en-US");
    // The device publishes the models package where the workspace's host keeps them.
    spec.provided = vec![tilo_workspace_records::models::package()];
    let mut session = Session::brokered_as(&route, spec, super::Window::in_harness);
    platform.models(&presets());
    session.settle();
    // The compositor's serial of the person's click, as the window reads it with the event.
    session.window.press_named("ChatGPT");
    let issued = tilo_ui_base::press::current().expect("the harness issued the press a serial");
    session.settle();
    tilo_ui_base::press::forget();

    let calls: Vec<_> = session
        .sent
        .borrow()
        .iter()
        .filter_map(|request| match request {
            CollabRequest::RemoteAction {
                message: RemoteActionMessage::Invoke(invoke),
                press,
            } => Some((invoke.clone(), *press)),
            _ => None,
        })
        .collect();
    let [(call, press)] = calls.as_slice() else {
        panic!("the press sends the sign-in alone: {calls:?}");
    };
    assert_eq!(
        call.target,
        ui::tilo_actions::remote::application_action_target(
            &route.cluster_id.to_string(),
            "tilo.models",
            "models",
            "begin-sign-in",
        ),
        "the call goes to the models' provider"
    );
    assert_eq!(*press, Some(issued), "the call names the person's press");
}

/// The listing with a provider the person added that still waits for its key.
fn keyless() -> serde_json::Value {
    serde_json::json!({
        "providers": [{
            "id": "fake",
            "name": "Fake",
            "protocol": "open-ai-compatible",
            "endpoint": "http://127.0.0.1:1/v1",
            "enabled": true,
            "models": [],
        }],
        "presets": [],
    })
}

/// The key the person types in the Assistant's window goes to the provider that keeps the
/// workspace's models, naming the person's press, as the sign-in does: the press that gives the
/// workspace its model is theirs, so the models provider takes the key from them.
#[test]
fn a_key_typed_in_the_window_reaches_the_models_provider_naming_the_persons_press() {
    use collaboration::{CollabRequest, RouteSpec};
    use ui::tilo_actions::remote::RemoteActionMessage;

    let platform = readings::platform();
    let route = RouteSpec::app(ASSISTANT, uuid::Uuid::new_v4());
    let mut spec =
        tilolang_process::hosted::Spec::new(ASSISTANT, route.cluster_id.to_string(), 1, "ada")
            .in_language("en-US");
    spec.provided = vec![tilo_workspace_records::models::package()];
    let workspace = route.cluster_id.to_string();
    // The person's device signs each press, as the session hands the window its presses.
    let mut session = Session::brokered_as(&route, spec, move |mut hosted| {
        hosted.sign_presses(Box::new(move |press| {
            let call = super::signed_press((&workspace, ASSISTANT), press);
            let ada = ui::tilo_actions::Actor::member(ui::tilo_actions::MemberId::person("ada"));
            Some((
                serde_json::to_vec(&call).ok()?,
                serde_json::to_string(&ada).ok()?,
            ))
        }));
        super::Window::in_harness(hosted)
    });
    platform.models(&keyless());
    session.settle();
    session.window.press_named("Your Fake API key");
    session.settle();
    session.window.type_text("sk-fake");
    session.settle();
    session.window.press_named("Use this key");
    let issued = tilo_ui_base::press::current().expect("the harness issued the press a serial");
    session.settle();
    tilo_ui_base::press::forget();

    let calls: Vec<_> = session
        .sent
        .borrow()
        .iter()
        .filter_map(|request| match request {
            CollabRequest::RemoteAction {
                message: RemoteActionMessage::Invoke(invoke),
                press,
            } => Some((invoke.clone(), *press)),
            _ => None,
        })
        .collect();
    let set_key = ui::tilo_actions::remote::application_action_target(
        &route.cluster_id.to_string(),
        "tilo.models",
        "models",
        "set-key",
    );
    let Some((call, press)) = calls.iter().find(|(call, _)| call.target == set_key) else {
        panic!("the press sends the key to the models provider: {calls:?}");
    };
    assert!(
        format!("{call:?}").contains("sk-fake"),
        "the call carries the typed key: {call:?}"
    );
    assert_eq!(*press, Some(issued), "the call names the person's press");
}

/// Pressing to make the assistant, once the workspace has a model, is the person's press of the
/// Assistant's own action, and the call that makes the assistant in Chat is a step of that press:
/// the assistant is the person's to make, never the app's on its own.
#[test]
fn making_the_assistant_is_a_step_of_the_persons_press() {
    use collaboration::RouteSpec;
    use ui::tilo_actions::remote::{OWN_PROVIDER, application_provider};

    let platform = readings::platform();
    let route = RouteSpec::app(ASSISTANT, uuid::Uuid::new_v4());
    let mut spec =
        tilolang_process::hosted::Spec::new(ASSISTANT, route.cluster_id.to_string(), 1, "ada")
            .in_language("en-US");
    spec.provided = vec![tilo_workspace_records::models::package()];
    // Chat is installed beside it: the assistant is made in Chat's records.
    spec.installed
        .insert("so.tilo.chat".to_owned(), "so.tilo.chat".to_owned());
    let mut session = Session::brokered_as(&route, spec, super::Window::in_harness);
    platform.models(&keyed());
    session.settle();
    session.window.press_named("Set up the assistant");
    // The serial the harness issued the person's press: the compositor's next, as the window
    // reads it with the event. The step names it, never a serial a test made up.
    let issued = tilo_ui_base::press::current();
    session.settle();
    tilo_ui_base::press::forget();
    assert!(
        issued.is_some(),
        "the harness issued the press a serial: the person's own"
    );

    let calls = invokes(&session);
    let Some((pressed, press)) = calls
        .iter()
        .find(|(call, _)| call.target.provider == OWN_PROVIDER)
    else {
        panic!("the press is the Assistant's own action: {calls:?}");
    };
    assert_eq!(pressed.target.address.action, "make_assistant");
    assert_eq!(*press, issued, "the press names the person's click");
    let Some((made, _)) = calls.iter().find(|(call, _)| {
        application_provider(&call.target.provider).is_some_and(|(_, app)| app == "so.tilo.chat")
    }) else {
        panic!("the press makes the assistant in Chat: {calls:?}");
    };
    assert_eq!(
        made.on_behalf_of,
        Some(pressed.invocation),
        "making the assistant is a step of the person's press"
    );
}

/// The calls the window's instance sent the dispatch, each with the press it names.
fn invokes(session: &Session) -> Vec<(ui::tilo_actions::remote::InvokeRequest, Option<u32>)> {
    use collaboration::CollabRequest;
    use ui::tilo_actions::remote::RemoteActionMessage;
    session
        .sent
        .borrow()
        .iter()
        .filter_map(|request| match request {
            CollabRequest::RemoteAction {
                message: RemoteActionMessage::Invoke(invoke),
                press,
            } => Some((invoke.clone(), *press)),
            _ => None,
        })
        .collect()
}
