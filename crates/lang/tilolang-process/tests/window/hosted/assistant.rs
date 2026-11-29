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
            .node_named("Choose the AI your assistant uses")
            .is_some(),
        "the window asks for a model"
    );
    assert!(
        session.window.node_named("Use an API key").is_none(),
        "no key is offered before the listing names a provider"
    );

    platform.models(&presets());
    session.settle();
    assert!(
        session.window.node_named("Use an API key").is_some(),
        "the listing that came after the window opened offers its providers"
    );

    platform.models(&keyed());
    session.settle();
    assert!(
        session
            .window
            .node_named("Choose the AI your assistant uses")
            .is_none(),
        "a workspace with a model is past choosing one"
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
    tilo_ui_base::press::note(7);
    session.window.press_named("Sign in with ChatGPT");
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
    assert_eq!(*press, Some(7), "the call names the person's press");
}
