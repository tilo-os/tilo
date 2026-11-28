//! What a process says first on its connection to its session's services:
//! the app and the workspace its launch was for.
//!
//! The connection is already the process's own — the launcher connected it,
//! or a surface app connected the socket its session named — and the broker
//! on the other end admits it only for a launch the session recorded for
//! that very process (`/proc` credentials and start time included). The
//! handoff therefore grants nothing by itself: it names which of the
//! launch's records this connection is, so a launcher-written statement can
//! never stand for a process the session did not start.

use std::io::Write;

use wire_frame::Framing;

pub const PROTOCOL_VERSION: u16 = 1;

/// Prefix that separates an authenticated connection from a raw diagnostic
/// client. It is deliberately not an authority: the broker still verifies
/// the peer process against the session's launch record before it accepts
/// the following frame.
pub const MAGIC: [u8; 4] = *b"QCL1";

/// After [`MAGIC`]: a little-endian `u32` length, then the JSON handoff. It
/// is deliberately tiny: it only binds a socket to the session's
/// already-created process record, while the certificate the app presents
/// still decides workspace membership and delegated-agent authority.
pub const FRAMING: Framing = Framing::little_endian(1024).reject_empty();

pub fn write(stream: &mut impl Write, app_id: &str, workspace_id: &str) -> std::io::Result<()> {
    write_launch(
        stream,
        &serde_json::json!({
            "protocol": PROTOCOL_VERSION,
            "app_id": app_id,
            "workspace_id": workspace_id,
        }),
    )
}

/// Name the app a connection is for where its launch belongs to no workspace: a session's own
/// view, such as its lock screen before anyone signed in. `workspace_id` reads as null, which
/// names no workspace at all: the broker admits the connection only where no launch of a
/// workspace is claimed, and one naming a workspace is attested against that launch as ever.
pub fn write_without_workspace(stream: &mut impl Write, app_id: &str) -> std::io::Result<()> {
    write_launch(
        stream,
        &serde_json::json!({
            "protocol": PROTOCOL_VERSION,
            "app_id": app_id,
            "workspace_id": serde_json::Value::Null,
        }),
    )
}

/// Name the app, workspace and window instance a collaboration connection the
/// session makes for one of its windows is for: the broker attests it
/// against the launch record of exactly that window, so two windows of one
/// app in one workspace never take each other's.
pub fn write_window(
    stream: &mut impl Write,
    app_id: &str,
    workspace_id: &str,
    window_instance: u64,
) -> std::io::Result<()> {
    write_launch(
        stream,
        &serde_json::json!({
            "protocol": PROTOCOL_VERSION,
            "app_id": app_id,
            "workspace_id": workspace_id,
            "window_instance": window_instance,
        }),
    )
}

pub fn write_executing(
    stream: &mut impl Write,
    app_id: &str,
    workspace_id: &str,
) -> std::io::Result<()> {
    #[cfg(not(target_os = "linux"))]
    return write(stream, app_id, workspace_id);
    #[cfg(target_os = "linux")]
    {
        let bytes = serde_json::to_vec(&serde_json::json!({
            "protocol": PROTOCOL_VERSION,
            "app_id": app_id,
            "workspace_id": workspace_id,
            "executing_peer": true,
        }))
        .map_err(std::io::Error::other)?;
        stream.write_all(&MAGIC)?;
        FRAMING.write(stream, &bytes)?;
        stream.flush()
    }
}

fn write_launch(stream: &mut impl Write, value: &serde_json::Value) -> std::io::Result<()> {
    let bytes = serde_json::to_vec(value)
        .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))?;
    let frame = FRAMING.encode(&bytes)?;
    stream.write_all(&MAGIC)?;
    stream.write_all(&frame)?;
    stream.flush()
}
