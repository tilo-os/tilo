//! An app's own records, kept while the workspace has it installed
//! ([`tilo_action_policy::roles::app_records_grant`]): when a write the app made by itself (a
//! trigger, a migration) is refused because it is not installed, or whoever installed it can't
//! reach its records now, the refusal is said in the words a person reads, so the app tells them
//! it can't keep its records rather than failing where nobody looks.

use collab_types::store::wire::Command;
use tilo_action_policy::Context;
use tilo_resource_store::Stamp;

use super::super::Workspaces;

/// The message a refused write of an app's own records is said in.
const TAKEN_BACK: &str = "app-records-taken-back";
/// The message a refused write of an app no member installed in the workspace is said in.
const NOT_INSTALLED: &str = "app-records-not-installed";
/// The message a refused write of a development build is said in: installing one gives it
/// nothing, so it never kept its records.
const DEV_BUILD: &str = "app-records-dev-build";

/// Whether `stamp` names `app` itself as the one who made the write: the app acting by itself,
/// with no person at it.
pub(super) fn by_app(stamp: &Stamp, app: &str) -> bool {
    matches!(stamp.invoked_by(), Some(tilo_actions::Actor::App(by)) if by.as_str() == app)
}

/// Whether any write of `command` is made by `app` itself ([`by_app`]).
pub(super) fn written_by_app(command: &Command, app: &str) -> bool {
    match command {
        Command::Put { stamp, .. }
        | Command::Remove { stamp, .. }
        | Command::Edit { stamp, .. }
        | Command::Checkpoint { stamp, .. }
        | Command::Undo { stamp, .. }
        | Command::UndoMany { stamp, .. }
        | Command::Restore { stamp, .. } => by_app(stamp, app),
        Command::Batch(commands) => commands.iter().any(|command| written_by_app(command, app)),
        _ => false,
    }
}

/// Whether a write of `command` names no one who made it: a record's write is the app's own or
/// a member's, and says which, so admission decides it by that one's grants.
pub(super) fn names_no_one(command: &Command) -> bool {
    match command {
        Command::Put { stamp, .. }
        | Command::Remove { stamp, .. }
        | Command::Edit { stamp, .. }
        | Command::UndoMany { stamp, .. } => stamp.invoked_by().is_none(),
        Command::Batch(commands) => commands.iter().any(names_no_one),
        _ => false,
    }
}

/// Why a write of `app` that names no one is refused ([`names_no_one`]).
pub(super) fn nameless(app: &str) -> String {
    format!(
        "a write of {app} names no one who made it: a write the app makes by itself names the \
         app, and one it makes for a member names that member"
    )
}

/// An app's name as a person reads it: the last segment of its id, in sentence case.
fn app_name(app: &str) -> String {
    tilo_actions::field_type::label_of(app.rsplit('.').next().unwrap_or(app))
}

impl Workspaces {
    /// What to say of `error`, the workspace's refusal of a write `app` made by itself in
    /// `workspace`: when the app may not change its own records there, as the workspace's grants
    /// naming it decide (the same decision the write's admission made), that it can't keep its
    /// records and how a member gives that back; otherwise `error` as it is.
    pub(super) async fn app_write_refused(
        &self,
        workspace: &str,
        app: &str,
        error: String,
    ) -> String {
        let Some(policy) = self.policy_of(workspace).await else {
            return error;
        };
        let keeps = tilo_action_policy::roles::app_keeps_its_records(
            &policy,
            app,
            &Context::at_time(tilo_clock::wall()),
        );
        if keeps {
            return error;
        }
        // Never installed, nothing was taken back: the app is installed, not given its
        // permission back. One the workspace only names, pending (a default app no source
        // offered yet), was never installed either.
        let Ok(state) = self.workspace(workspace).await else {
            return error;
        };
        let running = {
            let hosted = state.lock().await;
            hosted
                .peer()
                .governance()
                .app_version(app)
                .filter(|installed| installed.release.pending.is_none())
        };
        let said = match running {
            None => NOT_INSTALLED,
            Some(installed) if installed.release.dev => DEV_BUILD,
            Some(_) => TAKEN_BACK,
        };
        let mut args = tilo_history::FluentArgs::new();
        args.set("app", app_name(app));
        crate::i18n::message(None, said, &args)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_refusal_names_the_app_and_what_gives_it_back() {
        let mut args = tilo_history::FluentArgs::new();
        args.set("app", app_name("so.tilo.clocks"));
        let said = crate::i18n::message(None, TAKEN_BACK, &args);
        assert!(said.contains("Clocks"), "{said}");
        assert!(said.contains("owner"), "it says who gives it back: {said}");
        assert!(!said.contains("carry on"), "{said}");
        let dev = crate::i18n::message(None, DEV_BUILD, &args);
        assert!(
            dev.contains("development build") && dev.contains("package file"),
            "{dev}"
        );
        assert_ne!(crate::i18n::message(Some("de-DE"), DEV_BUILD, &args), dev);
        let german = crate::i18n::message(Some("de-DE"), TAKEN_BACK, &args);
        assert_ne!(german, said, "the message is translated");
        assert!(german.contains("Clocks"), "{german}");
        let absent = crate::i18n::message(None, NOT_INSTALLED, &args);
        assert!(
            absent.contains("Clocks") && absent.contains("install"),
            "{absent}"
        );
        assert!(!absent.contains("took back"), "{absent}");
        let german = crate::i18n::message(Some("de-DE"), NOT_INSTALLED, &args);
        assert_ne!(german, absent, "the message is translated");
    }
}
