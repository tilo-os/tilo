//! Whether an account of this computer holds a workspace, as the computer's daemon says: what the
//! document-media socket asks before it opens a workspace's media to any account but its own, the
//! daemon's and root's.
//!
//! The daemon answers it from the person its sign-in recorded for the account and its copy of the
//! workspace, and answers root and its own account alone: any other account is answered as a
//! request the seats do not answer is, so no person learns from it who holds which workspace.

/// The daemon's native request: `{"native": HOLDS, "uid": UID, "workspace": ID}`, answered
/// `{"holds": bool}`, or `{"error": why}` when the daemon cannot say yet.
pub const HOLDS: &str = "seats#holds";

/// The request line asking whether the account `uid` holds `workspace`, newline included.
#[must_use]
pub fn request(uid: u32, workspace: &str) -> String {
    let mut line =
        serde_json::json!({"native": HOLDS, "uid": uid, "workspace": workspace}).to_string();
    line.push('\n');
    line
}

/// What the daemon's answer `line` says.
///
/// # Errors
/// It said no `holds`: why, in the daemon's words where it gave them. The asker refuses then.
pub fn answer(line: &str) -> Result<bool, String> {
    let answer: serde_json::Value = serde_json::from_str(line)
        .map_err(|error| format!("this computer's daemon answered what does not read: {error}"))?;
    answer
        .get("holds")
        .and_then(serde_json::Value::as_bool)
        .ok_or_else(
            || match answer.get("error").and_then(serde_json::Value::as_str) {
                Some(why) => why.to_owned(),
                None => format!("this computer's daemon did not say: {answer}"),
            },
        )
}
