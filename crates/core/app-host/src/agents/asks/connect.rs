//! Password-card connect prompt, refusal, and calendar/mail settlement wording helpers.

pub const MAIL_ASKED: &str = "Your person is asked in your conversation with them for the password of \
     this mail account, in a protected field you cannot read. Nothing is signed in yet. Tell \
     them in one line to type it there. Once they have, this server signs the account in and \
     you are told; a password that is not accepted is asked for again by this server itself. \
     Do not make this call again.";

pub const MAIL_WAITS: &str = "Your person was asked for the password of this mail account before, in a \
     protected field of your conversation with them, and has not typed it yet. Nothing is \
     signed in yet. Tell them it waits for them there, and do not make this call again.";

pub const MAIL_INTERRUPTED: &str = "The server restarted while this mail account was being signed in. \
     Tell your assistant again if it is still wanted.";

pub const CALENDAR_ASKED: &str = "Your person is asked in your conversation with them for the password \
     of this calendar account, in a protected field you cannot read. Nothing is connected yet. \
     Tell them to type it there. Once they have, the account is connected for reading only and \
     you are told which calendars it has: do not make this call again.";

pub const CALENDAR_WAITS: &str = "Your person was asked for the password of this calendar account \
     before, in a protected field of your conversation with them, and has not typed it yet. \
     Nothing is connected yet. Tell them it waits for them there, and do not make this call again.";

pub const CALENDAR_INTERRUPTED: &str = "The server restarted while this calendar was being connected. \
     Tell your assistant again if it is still wanted.";

pub const TYPED: &str = "they typed the password where you cannot read it";
pub const DECLINED: &str = "they declined to type the password";
const MOST_NAMES_BYTES: usize = 600;

/// Whether a password connect card is for a Mail or Calendar account.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConnectKind {
    Mail,
    Calendar,
}

impl ConnectKind {
    #[must_use]
    pub const fn asked_note(self) -> &'static str {
        match self {
            Self::Mail => MAIL_ASKED,
            Self::Calendar => CALENDAR_ASKED,
        }
    }

    #[must_use]
    pub const fn waits_note(self) -> &'static str {
        match self {
            Self::Mail => MAIL_WAITS,
            Self::Calendar => CALENDAR_WAITS,
        }
    }

    #[must_use]
    pub const fn interrupted_note(self) -> &'static str {
        match self {
            Self::Mail => MAIL_INTERRUPTED,
            Self::Calendar => CALENDAR_INTERRUPTED,
        }
    }

    #[must_use]
    pub const fn noun_app_verb(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::Mail => ("A mail account's", "Mail", "signed in"),
            Self::Calendar => ("Their calendar's", "Calendar", "connected"),
        }
    }
}

/// Settled outcome rendered for a password-card connect attempt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConnectOutcome {
    pub status: &'static str,
    pub told: Option<String>,
    pub answered: &'static str,
    pub came: String,
}

/// Format calendar display names bounded to `MOST_NAMES_BYTES`.
#[must_use]
pub fn names_of(calendars: &[String], none: &str) -> String {
    let (mut names, mut left) = (String::new(), calendars.len());
    for name in calendars {
        if names.len().saturating_add(name.len()) > MOST_NAMES_BYTES {
            break;
        }
        if !names.is_empty() {
            names.push_str(", ");
        }
        names.push('"');
        names.push_str(name);
        names.push('"');
        left = left.saturating_sub(1);
    }
    match (names.is_empty(), left) {
        (true, 0) => none.to_owned(),
        (true, _) => format!("{left} calendars"),
        (false, 0) => names,
        (false, _) => format!("{names} and {left} more"),
    }
}

#[must_use]
pub fn connected_calendar(calendars: &[String]) -> ConnectOutcome {
    let names = names_of(calendars, "none yet");
    ConnectOutcome {
        status: "done",
        told: Some(format!(
            "Connected for reading only. Its calendars: {names}."
        )),
        answered: TYPED,
        came: format!(
            "The account is connected for reading only: nothing is ever written to \
             that calendar server. You are named for it and read it with the calendar \
             actions. Its calendars, as the calendar server names them: {names}."
        ),
    }
}

#[must_use]
pub fn signed_in_mail(address: &str, reads: &str, sends: &str) -> ConnectOutcome {
    ConnectOutcome {
        status: "done",
        told: Some(format!(
            "Signed in. Its mail is read at {reads} and sent through {sends}."
        )),
        answered: TYPED,
        came: format!(
            "The mail account {address} is signed in on your person's server: its mail is read \
             at {reads} and sent through {sends}. You are named for it and read, search and draft \
             its mail with the mail actions. Tell them in one line that it is signed in."
        ),
    }
}

#[must_use]
pub fn failed_connect(noun: &str, verb: &str, why: &impl std::fmt::Display) -> ConnectOutcome {
    ConnectOutcome {
        status: "failed",
        told: Some(format!(
            "Your {noun} was not {verb}: {why}. What you typed is not kept."
        )),
        answered: TYPED,
        came: format!(
            "It was not {verb}: {why}. Nothing was kept, and what they typed is not kept either. \
             Tell them so; they tell you again when they want to retry."
        ),
    }
}

#[must_use]
pub fn declined_connect(verb: &str) -> ConnectOutcome {
    ConnectOutcome {
        status: "dropped",
        told: None,
        answered: DECLINED,
        came: format!("Nothing was {verb}."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_outcomes_render_cleanly() {
        assert_eq!(names_of(&[], "none yet"), "none yet");
        assert_eq!(
            names_of(&["Work".into(), "Personal".into()], "none"),
            "\"Work\", \"Personal\""
        );
        let long: Vec<String> = (0..30)
            .map(|i| format!("Calendar number {i:02} with long name"))
            .collect();
        let bounded = names_of(&long, "none");
        assert!(bounded.contains("and") && bounded.contains("more"));

        let cal = connected_calendar(&["Home".into()]);
        assert_eq!(cal.status, "done");
        assert!(cal.came.contains("\"Home\""));
        let declined = declined_connect("signed in");
        assert_eq!(declined.status, "dropped");
        assert_eq!(declined.came, "Nothing was signed in.");
        let failed = failed_connect("mail account", "signed in", &"invalid password");
        assert_eq!(failed.status, "failed");
        assert!(failed.came.contains("invalid password"));
    }
}
