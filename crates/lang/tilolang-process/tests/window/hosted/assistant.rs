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
    session.window.press_named("Choose a model");
    session.settle();
    assert!(
        session.window.node_named("Continue with ChatGPT").is_some(),
        "sign-in is available before the provider listing arrives"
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

    // A late listing must leave all four choices inside the open dialog.
    for name in [
        "Continue with ChatGPT",
        "GitHub Copilot",
        "Claude",
        "Gemini",
    ] {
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
        session.window.node_named("Continue with ChatGPT").is_none(),
        "a workspace with a model is past choosing one"
    );
    // A model set up elsewhere leaves the assistant for the person to make: the window offers
    // it, and makes nothing on its own.
    assert!(
        session.window.node_named("Start chat").is_some(),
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
    session.window.press_named("Choose a model");
    session.settle();
    // The compositor's serial of the person's click, as the window reads it with the event.
    session.window.press_named("Continue with ChatGPT");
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
    // The field's submit action and the button have the same name.
    let button = session
        .window
        .a11y()
        .into_iter()
        .find_map(|(_, node)| {
            (node.role() == ui::accesskit::Role::Button && node.label() == Some("Use this key"))
                .then(|| node.bounds())
                .flatten()
        })
        .expect("the window draws the button that saves the key");
    session.window.click_at(
        f64::midpoint(button.x0, button.x1),
        f64::midpoint(button.y0, button.y1),
    );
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

/// The workspace receives the request only on the person's press. A refusal leaves
/// the composer open to retry, without another request on a later frame.
#[test]
fn making_the_assistant_is_a_step_of_the_persons_press() {
    let platform = readings::platform();
    platform.models(&keyed());
    let mut session = Session::new(ASSISTANT, "ada");
    assert!(platform.agent_requests().is_empty());
    session.window.press_named("Start chat");
    let issued = tilo_ui_base::press::current().expect("the harness issued a serial");
    session.settle();
    tilo_ui_base::press::forget();
    assert!(
        session
            .window
            .node_named("You couldn’t start a chat. Check your workspace permissions.")
            .is_some()
    );
    assert!(session.window.node_named("Start chat").is_some());
    assert_eq!(
        platform.agent_requests(),
        vec![(Some(issued), serde_json::json!("Assistant"))]
    );
}
