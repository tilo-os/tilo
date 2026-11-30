//! The module's side of the exchange with the runtime: one buffer the runtime writes a request
//! into and reads the answer from, and one call.
//!
//! The runtime asks for a buffer of the request's length (`tilolang_rust_buffer(len) ->
//! address`), writes the request there, and calls `tilolang_rust_call(len) -> address << 32 |
//! answer length`. A request is JSON `{"view": bool, "name": text, "input": text}`; an answer is
//! `{"ok": text}` (a view's text is its component tree) or `{"err": text}`.

use std::cell::RefCell;

use crate::Package;

thread_local! {
    static BUFFER: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

fn address(buffer: &[u8]) -> u32 {
    u32::try_from(buffer.as_ptr().addr()).unwrap_or(0)
}

/// Make the buffer `len` bytes long and say where it is.
#[must_use]
pub fn buffer(len: u32) -> u32 {
    BUFFER.with(|buffer| {
        let mut buffer = buffer.borrow_mut();
        buffer.clear();
        buffer.resize(usize::try_from(len).unwrap_or(0), 0);
        address(&buffer)
    })
}

/// Answer the request in the buffer's first `len` bytes with `package`, leaving the answer in the
/// buffer.
#[must_use]
pub fn call(package: &dyn Package, len: u32) -> u64 {
    BUFFER.with(|buffer| {
        let mut buffer = buffer.borrow_mut();
        let len = usize::try_from(len).unwrap_or(0).min(buffer.len());
        *buffer = answer(package, buffer.get(..len).unwrap_or_default());
        (u64::from(address(&buffer)) << 32) | u64::try_from(buffer.len()).unwrap_or(0)
    })
}

/// `package`'s answer to the request bytes `request`, as the module's call gives it to the
/// runtime. A package's tests can ask it natively, over the same bytes.
#[must_use]
pub fn answer(package: &dyn Package, request: &[u8]) -> Vec<u8> {
    let answered = match serde_json::from_slice::<serde_json::Value>(request) {
        Ok(request) => {
            let text = |field: &str| {
                request
                    .get(field)
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default()
            };
            let (name, input) = (text("name"), text("input"));
            if request
                .get("view")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false)
            {
                package.view(name, input).map(|node| node.to_json())
            } else {
                package.call(name, input)
            }
        }
        Err(error) => Err(format!("the runtime's request is no JSON: {error}")),
    };
    let answer = match answered {
        Ok(text) => serde_json::json!({ "ok": text }),
        Err(why) => serde_json::json!({ "err": why }),
    };
    serde_json::to_vec(&answer).unwrap_or_default()
}
