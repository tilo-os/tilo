//! Each press of the person at a tilolang window is signed as this device, theirs: the window asks
//! on a connection of its own, which the app's shared process never holds, and the writes the press
//! makes keep the call, so the workspace credits them to the person rather than to the app.

use std::sync::Arc;

use runtime_portal::device_processes::{Press, PressSigned};
use runtime_portal::packet::Packet as _;
use runtime_portal::process_link::Descriptor;

/// What signs, as the device, each press of the person at a window: the call for one act (a JSON
/// object) at a window of the app in the workspace, as JSON, and the member it names
/// ([`PressSigned`]).
pub(crate) type SignsPresses =
    dyn Fn((&str, &str), &str) -> Result<(Vec<u8>, String), String> + Send + Sync;

/// The window's end of a new presses connection for `app` in `workspace`, whose presses `signs`
/// signs on a thread of its own ([`serve`]).
///
/// # Errors
/// The connection could not be made.
pub(crate) fn connection(
    (workspace, app): (&str, &str),
    signs: Arc<SignsPresses>,
) -> std::io::Result<Descriptor> {
    let (window, ours) = runtime_portal::packet::pair()?;
    serve(ours, (workspace.to_owned(), app.to_owned()), signs);
    Ok(window)
}

/// Answer each press `presses` asks the device to sign, for `app` in `workspace`, with what
/// `signs` makes of it, on a thread of its own, until the window lets go of its end.
pub(crate) fn serve(
    presses: Descriptor,
    (workspace, app): (String, String),
    signs: Arc<SignsPresses>,
) {
    let signing = std::thread::Builder::new()
        .name("tilolang-presses".into())
        .spawn(move || {
            while let Ok(Some(Press { act })) = Press::receive(&presses) {
                let answer = match signs((&workspace, &app), &act) {
                    Ok((call, invoker)) => PressSigned::Signed { call, invoker },
                    Err(why) => {
                        tracing::warn!(%why, app, "a press in its window was not signed");
                        PressSigned::Refused(why)
                    }
                };
                if let Err(error) = answer.send(&presses) {
                    tracing::debug!(%error, app, "a window let go of its presses");
                    return;
                }
            }
        });
    if let Err(error) = signing {
        tracing::error!(%error, "a window's presses are signed by no one");
    }
}
