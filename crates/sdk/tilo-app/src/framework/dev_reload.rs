//! The symbols a `thin` app library exports so `tilolang dev` can run new code inside the windows
//! the process already has.

use ui_app::widget::AppWidget;

/// Address of the `ui` this library linked. The host compares it with its own and refuses the
/// library when they differ.
pub fn linked_ui() -> *const () {
    ui_app::app::dev_stamp_addr()
}

/// Build the mounted window's root again and hand it, with the decoders of the edits it makes, to
/// the host's `ui`.
///
/// Returns `1` when the root was published. The carets and selections already in the open windows
/// are restored by the host after it installs this tree. The decoders must come from this library
/// too: the view encodes its edits with this code, which the running code may not read.
pub fn publish_root(mount: &'static dyn ui_app::mount::Mounted) -> i32 {
    let prepared = match super::mount::prepare(mount, &ui_app::launch::LaunchArgs::component()) {
        Ok(prepared) => prepared,
        Err(error) => {
            tracing::error!(%error, "the window's root could not be built again");
            return 0;
        }
    };
    let view: Box<dyn AppWidget> = prepared.root;
    ui_app::app::publish_dev_root(ui_app::app::DevRoot {
        view,
        registry: tilo_actions::ActionRegistry::new(),
    });
    1
}

/// Copy one window's state back to the host.
///
/// # Safety
/// `state` points at `state_len` readable bytes. `out` points at `out_cap` writable bytes. Both
/// live for this call.
pub unsafe fn copy_window_state(
    state: *const u8,
    state_len: usize,
    out: *mut u8,
    out_cap: usize,
) -> isize {
    if state_len > out_cap || (state_len > 0 && (state.is_null() || out.is_null())) {
        return -1;
    }
    if state_len > 0 {
        // SAFETY: the caller upholds the pointer contract above.
        unsafe { std::ptr::copy_nonoverlapping(state, out, state_len) };
    }
    isize::try_from(state_len).unwrap_or(-1)
}
