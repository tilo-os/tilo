//! The Assistant's window before the workspace has a model: it offers what the host that keeps
//! the providers lists, however late that list reaches the window.

use super::{Session, readings};

const ASSISTANT: &str = "so.tilo.assistant";

/// The providers' listing with one provider a person may add with a key, and none set up.
fn listing() -> serde_json::Value {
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

#[test]
fn the_setup_offers_the_providers_a_listing_names_after_the_window_opened() {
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

    platform.models(&listing());
    session.settle();

    assert!(
        session.window.node_named("Use an API key").is_some(),
        "the listing that came after the window opened offers its providers"
    );
}
