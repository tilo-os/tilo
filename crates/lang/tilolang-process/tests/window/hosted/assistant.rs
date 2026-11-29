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
