//! The workspace's trust list, read and changed through the desktop's action
//! API: one reader with the device daemon, the launcher and the Store.

use tilo_control::packages::{RevokedPublisher, TrustAttestor};

/// The workspace's trusted attestors and revoked publishers, as the desktop answers them.
///
/// An offline store (`--offline-store`) belongs to no workspace: a session's setup or an image
/// build writes it before any desktop exists, and every package in it is that state's own build.
/// There is no workspace to ask, and asking one anyway reaches whichever device daemon this
/// machine runs, whose answer waits on a desktop that is not serving this store — the whole of
/// every install's time in a fresh state. None of a workspace's lists apply there, though one a
/// caller names ([`tilo_control::packages::WORKSPACE_TRUST_ENV`]) still does.
pub fn trust() -> (Vec<TrustAttestor>, Vec<RevokedPublisher>) {
    reading(
        tilo_control::packages::trust_from_env(),
        package_store::system_settings::is_offline_build(),
        tilo_control::packages::trust,
    )
}

fn reading(
    named: Option<(Vec<TrustAttestor>, Vec<RevokedPublisher>)>,
    offline: bool,
    read: impl FnOnce() -> (Vec<TrustAttestor>, Vec<RevokedPublisher>),
) -> (Vec<TrustAttestor>, Vec<RevokedPublisher>) {
    match (named, offline) {
        (Some(named), _) => named,
        (None, true) => (Vec::new(), Vec::new()),
        (None, false) => read(),
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    fn an_attestor() -> (Vec<TrustAttestor>, Vec<RevokedPublisher>) {
        (
            vec![TrustAttestor {
                id: "an-attestor".into(),
                pubkey_hex: "00".repeat(32),
                scope: "all".into(),
            }],
            Vec::new(),
        )
    }

    #[test]
    fn an_offline_store_asks_no_desktop_for_a_workspaces_trust() {
        let asked = Cell::new(false);
        let read = || {
            asked.set(true);
            an_attestor()
        };
        assert!(reading(None, true, read).0.is_empty());
        assert!(!asked.get(), "an offline store asks no desktop");
        assert_eq!(reading(None, false, read).0.len(), 1);
        assert!(asked.get(), "a store that is a workspace's asks it");
    }

    #[test]
    fn a_list_the_caller_names_stands_where_no_desktop_can_be_asked() {
        let unasked = || panic!("a named list is not asked of a desktop");
        assert_eq!(reading(Some(an_attestor()), true, unasked).0.len(), 1);
        assert_eq!(reading(Some(an_attestor()), false, unasked).0.len(), 1);
    }
}
