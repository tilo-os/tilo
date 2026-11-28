use std::time::Duration;

use super::*;

/// Sessions of a device whose first host answers nothing, as one dropped mid-handshake does, and
/// whose next ones answer.
struct Answering {
    opened: usize,
    drops: usize,
    refusal: Option<&'static str>,
    holds_as_member: bool,
}

#[derive(Debug, PartialEq)]
struct Session(usize);

impl Sessions for Answering {
    type Session = Session;

    async fn open(&mut self) -> Result<Session, CertifyError> {
        self.opened = self.opened.saturating_add(1);
        Ok(Session(self.opened))
    }

    async fn join(&mut self, session: &Session, _own: &str) -> Result<(), CertifyError> {
        if let Some(reason) = self.refusal {
            return Err(CertifyError::Denied(reason.to_owned()));
        }
        if session.0 <= self.drops {
            return Err(CertifyError::Unanswered);
        }
        Ok(())
    }

    fn member(&self, _own: &str) -> bool {
        self.holds_as_member
    }
}

fn answering(drops: usize) -> Answering {
    Answering {
        opened: 0,
        drops,
        refusal: None,
        holds_as_member: false,
    }
}

/// A session whose host answers nothing before it ends, as the phone's first entry to its host
/// did, is a reason to try the next one: the person's own workspace is entered on the second.
#[tokio::test]
async fn a_session_that_ends_before_the_host_answers_is_tried_again() {
    let mut sessions = answering(1);
    let entered = enter_trying(&mut sessions, "own", Duration::from_secs(5))
        .await
        .expect("a session answers");
    assert_eq!(entered, Session(2), "the next session entered it");
    assert_eq!(sessions.opened, 2, "two sessions were opened");
}

/// The device's own service holding the person's own workspace already, as it does once the entry
/// an ended session made comes up, is the enter done: no further session is opened.
#[tokio::test]
async fn a_workspace_the_device_holds_as_a_member_needs_no_session() {
    let mut sessions = Answering {
        holds_as_member: true,
        ..answering(1)
    };
    let entered = enter_trying(&mut sessions, "own", Duration::from_secs(5))
        .await
        .expect("the workspace is held already");
    assert_eq!(entered, Session(1));
    assert_eq!(sessions.opened, 1, "no second session is opened");
}

/// What the host refused is a refusal, not a lost session: the enter ends on the session that
/// heard it, and no other session is asked.
#[tokio::test]
async fn a_refusal_ends_the_enter_on_the_session_that_heard_it() {
    let mut sessions = Answering {
        refusal: Some("The workspace did not admit this device."),
        ..answering(1)
    };
    let entered = enter_trying(&mut sessions, "own", Duration::from_secs(5))
        .await
        .expect("a refusal is not a failure of the enter");
    assert_eq!(entered, Session(1));
    assert_eq!(sessions.opened, 1, "no other session is asked");
}
