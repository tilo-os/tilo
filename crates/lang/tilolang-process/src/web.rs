//! What `web.get` and `web.post` reach from an app this process runs: the web the device makes
//! for the app, once per request, under the app's network grant ([`crate::daemon_line::web`]).
//! This process's sandbox holds no network of its own, so the device is the one way out, and it
//! decides what the app may reach from the app it started this process for. The runtime keeps the
//! answer in the invocation's journal, so a replay answers from it instead of asking again.
//!
//! A timeout, a refused request and an unreachable server answer with status 0 and say why: the
//! app sees a value, never a trap.

use tilolang_tilo::runtime::run::WebRequest;
use tilolang_tilo::runtime::web::{MAX_BODY, TIMEOUT, WebReply};

/// Have the device make `request` on the web for this process's app.
pub fn fetch(request: &WebRequest) -> WebReply {
    let mut headers: Vec<(String, String)> = request
        .headers
        .iter()
        .filter_map(|line| {
            line.split_once(':')
                .map(|(name, value)| (name.trim().to_owned(), value.trim().to_owned()))
        })
        .collect();
    if let Some(tag) = &request.if_none_match {
        headers.push(("If-None-Match".to_owned(), tag.clone()));
    }
    let body = request.body_bytes().unwrap_or_default();
    let fetched = crate::daemon_line::web(
        crate::daemon_line::Web {
            method: &request.method,
            url: &request.url,
            headers: &headers,
            body: &body,
            most: MAX_BODY,
            wait: TIMEOUT,
        },
        &|| false,
    );
    match fetched {
        Ok(fetched) if !fetched.whole => {
            WebReply::failed(format!("the reply is larger than {MAX_BODY} bytes"))
        }
        Ok(fetched) => WebReply {
            status: fetched.status,
            status_text: fetched.status_text,
            headers: fetched
                .headers
                .into_iter()
                .map(|(name, value)| format!("{name}: {value}"))
                .collect(),
            body: fetched.body,
        },
        Err(reason) => WebReply::failed(reason),
    }
}
