//! Where every portal question is put to the person: in the workspace of the app that asks, and
//! once for each app and question. The same question of the same app while the first waits
//! raises no second card; it waits for the first card's answer.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use futures_util::FutureExt as _;
use futures_util::future::{BoxFuture, WeakShared};
use tilo_lock::MutexRecover as _;
use tilo_service::{Answer, AskSender, Question};

use crate::PortalCaller;

/// A card the person has yet to answer, which every repeat of its question waits on.
type Waiting = BoxFuture<'static, Option<Answer>>;

/// What tells a repeat from another question: the app, its workspace, the kind of question and
/// what it asks about.
type Fold = (String, Option<String>, String, String);

/// The session's questions, asked for apps.
#[derive(Clone)]
pub struct Asker {
    questions: AskSender,
    waiting: Arc<Mutex<HashMap<Fold, WeakShared<Waiting>>>>,
}

impl Asker {
    /// Asking through `questions`.
    #[must_use]
    pub fn new(questions: AskSender) -> Self {
        Self {
            questions,
            waiting: Arc::default(),
        }
    }

    /// Ask question `kind` about `subject` for `caller` as `handle`, the card showing
    /// `details`; `None` when the person declined. A repeat while the first waits joins it.
    pub async fn ask(
        &self,
        caller: &PortalCaller,
        handle: String,
        kind: &str,
        subject: String,
        details: serde_json::Value,
    ) -> Option<Answer> {
        let fold = (
            caller.app_id.clone(),
            caller.workspace.clone(),
            kind.to_owned(),
            subject,
        );
        let asked = {
            let mut waiting = self.waiting.lock_recover();
            waiting.retain(|_, first| first.upgrade().is_some());
            if let Some(first) = waiting.get(&fold).and_then(WeakShared::upgrade) {
                first
            } else {
                let questions = match &caller.workspace {
                    Some(workspace) => self.questions.in_workspace(workspace.clone()),
                    None => self.questions.clone(),
                };
                let question = Question {
                    handle,
                    kind: kind.into(),
                    app_id: Some(caller.app_id.clone()),
                    label: caller.app_id.clone(),
                    details,
                };
                let (table, key) = (Arc::clone(&self.waiting), fold.clone());
                // Asked once awaited, with the table let go: asking wakes whoever receives it.
                let asked = async move {
                    let answer = questions.ask(question).await;
                    // Answered: the same question asked from now on raises a card of its own.
                    table.lock_recover().remove(&key);
                    answer
                }
                .boxed()
                .shared();
                waiting.extend(asked.downgrade().map(|first| (fold, first)));
                asked
            }
        };
        asked.await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn caller() -> PortalCaller {
        PortalCaller {
            workspace: Some("studio".into()),
            ..PortalCaller::new("org.example.Recorder")
        }
    }

    fn ask<'a>(asker: &'a Asker, handle: &str, subject: &str) -> BoxFuture<'a, Option<Answer>> {
        let caller = caller();
        let (handle, subject) = (handle.to_owned(), subject.to_owned());
        async move {
            asker
                .ask(
                    &caller,
                    handle,
                    "portal.access",
                    subject,
                    serde_json::Value::Null,
                )
                .await
        }
        .boxed()
    }

    #[tokio::test]
    async fn a_repeat_waits_for_the_first_cards_answer() {
        let (asks, questions) = tilo_service::asks::channel();
        let asker = Asker::new(asks);
        let answering = async {
            tokio::task::yield_now().await;
            let pending = questions.pending();
            assert_eq!(pending.len(), 1, "one card: {pending:?}");
            assert_eq!(questions.workspace_of("a").as_deref(), Some("studio"));
            let answer = Answer {
                choice: Some(1),
                ..Answer::default()
            };
            assert!(questions.answer("a", answer));
        };
        let (first, second, ()) = tokio::join!(
            ask(&asker, "a", "camera"),
            ask(&asker, "b", "camera"),
            answering
        );
        assert_eq!(first.and_then(|answer| answer.choice), Some(1));
        assert_eq!(second.and_then(|answer| answer.choice), Some(1));

        // Once answered, the same question asks again.
        let again = ask(&asker, "c", "camera");
        let answering = async {
            tokio::task::yield_now().await;
            assert!(questions.decline("c"));
        };
        assert_eq!(tokio::join!(again, answering).0, None);
    }

    #[tokio::test]
    async fn another_question_or_app_gets_its_own_card() {
        let (asks, questions) = tilo_service::asks::channel();
        let asker = Asker::new(asks);
        let elsewhere = PortalCaller {
            workspace: Some("home".into()),
            ..caller()
        };
        let other = asker.ask(
            &elsewhere,
            "c".into(),
            "portal.access",
            "camera".into(),
            serde_json::Value::Null,
        );
        let answering = async {
            tokio::task::yield_now().await;
            assert_eq!(questions.pending().len(), 3, "three cards");
            assert_eq!(questions.workspace_of("c").as_deref(), Some("home"));
            for handle in ["a", "b", "c"] {
                assert!(questions.decline(handle));
            }
        };
        let _ = tokio::join!(
            ask(&asker, "a", "camera"),
            ask(&asker, "b", "screen"),
            other,
            answering
        );
    }

    /// Once the first card is answered, the same question raises a card of its own, even while a
    /// repeat has yet to take the answer it waited for.
    #[tokio::test]
    async fn an_answered_card_takes_no_more_repeats() {
        let (asks, questions) = tilo_service::asks::channel();
        let asker = Asker::new(asks);
        let mut first = ask(&asker, "a", "camera");
        let mut second = ask(&asker, "b", "camera");
        assert!(futures_util::poll!(&mut first).is_pending());
        assert!(futures_util::poll!(&mut second).is_pending());
        assert!(questions.answer("a", Answer::default()));
        assert!(first.await.is_some());
        let third = ask(&asker, "c", "camera");
        let answering = async {
            tokio::task::yield_now().await;
            assert!(questions.question("c").is_some(), "a card of its own");
            assert!(questions.decline("c"));
        };
        assert_eq!(tokio::join!(third, answering).0, None);
        assert!(second.await.is_some(), "the repeat has the first answer");
    }

    #[tokio::test]
    async fn a_repeat_that_stops_waiting_leaves_the_first_card() {
        let (asks, questions) = tilo_service::asks::channel();
        let asker = Asker::new(asks);
        let first = ask(&asker, "a", "camera");
        let answering = async {
            tokio::select! {
                _ = ask(&asker, "b", "camera") => panic!("the repeat was answered"),
                () = tokio::task::yield_now() => {}
            }
            assert!(questions.question("a").is_some(), "the first card stays");
            assert!(questions.answer("a", Answer::default()));
        };
        assert!(tokio::join!(first, answering).0.is_some());
    }
}
