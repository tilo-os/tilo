//! What this device and its keys signed into a workspace as their own admission, as its store
//! keeps it: the changes a key's next admission there builds on, so it never signs two changes under one number
//! ([`tilo_peer_state::own_admission::sign_entry`]). A copy of the workspace kept here holds them
//! in its history. Before one is, the file beside where the copy will be keeps what the
//! device's session signed and sent to the workspace's host: a hand-over of the workspace that
//! arrives before the host's answer, or after a restart, finds them there.

use super::{WorkspaceId, Workspaces};

/// The extension of the files that keep what a key of this device signed into a workspace it
/// keeps no copy of yet.
const SIGNED: &str = "signed";

/// One write to the files [`SIGNED`] names at a time: two sign-ins at once each read what the
/// other wrote.
static WRITING: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn writing() -> std::sync::MutexGuard<'static, ()> {
    WRITING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl Workspaces {
    fn signed_path(&self, workspace: WorkspaceId, device: &[u8; 32]) -> std::path::PathBuf {
        self.inner
            .dir
            .join(format!("{workspace}.{}.{SIGNED}", hex::encode(device)))
    }

    fn signed_before(&self, workspace: WorkspaceId, device: &[u8; 32]) -> Vec<Vec<u8>> {
        let path = self.signed_path(workspace, device);
        match std::fs::read(&path) {
            Ok(bytes) => postcard::from_bytes(&bytes).unwrap_or_else(|error| {
                tracing::warn!(path = %path.display(), %error, "what this device signed into a workspace does not read");
                Vec::new()
            }),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(error) => {
                tracing::warn!(path = %path.display(), %error, "what this device signed into a workspace was not read");
                Vec::new()
            }
        }
    }

    /// What `device`, this device or a key of it, signed into `workspace` as its own admission,
    /// with what it builds on: what the copy here holds of it, and what it signed before this
    /// device kept one. A change the copy's base replaced and holds as its state is left out: a
    /// later admission builds on that base, never on the history it started over from. Empty
    /// where it signed none. A caller that signs on top of it has the key's turn
    /// ([`tilo_peer_state::own_admission::signing_turn`]).
    #[must_use]
    pub fn own_admissions(&self, workspace: WorkspaceId, device: &[u8; 32]) -> Vec<Vec<u8>> {
        let copy = self.copy_now(workspace);
        let mut admissions = copy
            .as_ref()
            .map(|kept| kept.peer.own_admissions(device))
            .unwrap_or_default();
        let _writing = writing();
        let before = self.signed_before(workspace, device);
        // A change is held, and so no earlier admission to build on, only when the copy holds it
        // or its base does as the base's state. A base the copy did not verify, whose member list
        // does not list the device, or that keeps its row marked removed, holds nothing to drop:
        // the change stays in the file and is offered again, and the refusal names what the base
        // lacked.
        let held = |bytes: &Vec<u8>| -> bool {
            let Some(kept) = copy.as_ref() else {
                return false;
            };
            let Ok(change) = automerge::Change::try_from(bytes.as_slice()) else {
                return false;
            };
            if kept.peer.workspace_holds_change(&change.hash()) {
                return true;
            }
            match kept.peer.base_coverage(device, &change) {
                tilo_peer_state::BaseCoverage::Held => true,
                tilo_peer_state::BaseCoverage::NotCovered
                | tilo_peer_state::BaseCoverage::Removed => false,
                tilo_peer_state::BaseCoverage::Unproven(reason) => {
                    tracing::warn!(
                        workspace = %workspace,
                        device = %hex::encode(device),
                        %reason,
                        "a base names this device's admission but is not one this copy verified; \
                         keeping it to offer again"
                    );
                    false
                }
                tilo_peer_state::BaseCoverage::Unlisted => {
                    tracing::warn!(
                        workspace = %workspace,
                        device = %hex::encode(device),
                        "a base names this device's admission but its member list does not list \
                         it; keeping it to offer again"
                    );
                    false
                }
            }
        };
        let mut all_held = !before.is_empty();
        for change in before {
            if held(&change) {
                continue;
            }
            all_held = false;
            if !admissions.contains(&change) {
                admissions.push(change);
            }
        }
        if all_held {
            // The copy holds all of it, or its verified base does: the file has done its part.
            std::fs::remove_file(self.signed_path(workspace, device)).ok();
        }
        admissions
    }

    /// Keep `changes`, what `device` signed into `workspace` as its own admission and sends
    /// its host, for its next admission there to build on ([`Self::own_admissions`]).
    ///
    /// # Errors
    /// The file is not written.
    pub fn keep_own_admission(
        &self,
        workspace: WorkspaceId,
        device: &[u8; 32],
        changes: &[Vec<u8>],
    ) -> Result<(), String> {
        if changes.is_empty() {
            return Ok(());
        }
        let _writing = writing();
        let mut kept = self.signed_before(workspace, device);
        for change in changes {
            if !kept.contains(change) {
                kept.push(change.clone());
            }
        }
        let bytes = postcard::to_stdvec(&kept).map_err(|error| error.to_string())?;
        crate::workspace_files::atomic_write(&self.signed_path(workspace, device), &bytes)
            .map_err(|error| error.to_string())
    }

    /// Forget what `device` signed into `workspace` before this device kept a copy of it: the
    /// workspace refused it, so no copy holds it, and the device's next admission there signs
    /// its first change again rather than build on a refusal every copy would refuse after it.
    pub fn forget_own_admission(&self, workspace: WorkspaceId, device: &[u8; 32]) {
        let _writing = writing();
        std::fs::remove_file(self.signed_path(workspace, device)).ok();
    }

    /// Forget the row `device` signed into `workspace` for the invitation `invite_id`, and every
    /// row it signed after that one: a later row is signed on the earlier rows, so it goes with
    /// them rather than leaving a chain that builds on a change the workspace refused. Rows
    /// before it stay for the next admission to build on.
    ///
    /// The rows are kept in signing order, and a row carries an invitation's receipt only from
    /// the row that signed it and the rows built after it. The row that signed `invite_id` is
    /// therefore the first row carrying it, and the forget keeps what came before.
    pub(crate) fn forget_own_admission_rows(
        &self,
        workspace: WorkspaceId,
        device: &[u8; 32],
        invite_id: [u8; 32],
    ) {
        let _writing = writing();
        let path = self.signed_path(workspace, device);
        let kept = up_to_row_signing(self.signed_before(workspace, device), invite_id);
        if kept.is_empty() {
            std::fs::remove_file(path).ok();
            return;
        }
        match postcard::to_stdvec(&kept) {
            Ok(bytes) => {
                if let Err(error) = crate::workspace_files::atomic_write(&path, &bytes) {
                    tracing::warn!(path = %path.display(), %error, "the rows this device signed were not kept");
                }
            }
            Err(error) => {
                tracing::warn!(path = %path.display(), %error, "the rows this device signed do not write");
            }
        }
    }
}

/// Whether `row`, a change this device signed, carries `invite_id`: the receipt of the
/// invitation it signed its way in on.
pub(super) fn carries(row: &[u8], invite_id: [u8; 32]) -> bool {
    row.windows(invite_id.len())
        .any(|window| window == invite_id)
}

/// The rows before the first one carrying `invite_id`: the row that signed that invitation,
/// and every row signed after it, go.
fn up_to_row_signing(rows: Vec<Vec<u8>>, invite_id: [u8; 32]) -> Vec<Vec<u8>> {
    match rows.iter().position(|row| carries(row, invite_id)) {
        Some(signing) => rows.into_iter().take(signing).collect(),
        None => rows,
    }
}

#[cfg(test)]
mod tests {
    use super::up_to_row_signing;

    /// The boundary is the first row carrying the invitation, which is the row that signed it:
    /// a later row holding a copy of its id does not move the boundary. All rows from that
    /// boundary on go; the ones signed before it stay.
    #[test]
    fn a_later_rows_copy_of_the_id_does_not_move_the_boundary() {
        let (first, second) = ([7_u8; 32], [8_u8; 32]);
        let mut signed_first = vec![1, 2, 3];
        signed_first.extend_from_slice(&first);
        // A later row builds on the first and repeats its receipt.
        let mut built_on_first = vec![4, 5, 6];
        built_on_first.extend_from_slice(&first);
        built_on_first.extend_from_slice(&second);
        assert!(
            up_to_row_signing(vec![signed_first.clone(), built_on_first], first).is_empty(),
            "the row that signed it and the row built on it both go"
        );
        let mut signed_earlier = vec![7, 8, 9];
        signed_earlier.extend_from_slice(&second);
        let mut signed_after = vec![1, 2, 3];
        signed_after.extend_from_slice(&first);
        assert_eq!(
            up_to_row_signing(vec![signed_earlier.clone(), signed_after], first),
            vec![signed_earlier],
            "the row signed before it stays"
        );
    }
}
