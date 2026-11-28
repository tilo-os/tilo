//! A text editor that owns one document string, for tests that need a real document edit
//! behind a [`TextInput`]. A `TextInput` only edits its own buffer.

#![allow(
    clippy::unwrap_used,
    reason = "a test fixture fails the test that writes through it"
)]

use automerge::{AutoCommit, ChangeHash, ObjId, ObjType, ReadDoc, Value};

use tilo_ui_base::{widget::AppModel, widget::EventCtx, widget::ModelPath, widget::Widget as _};
use tilo_ui_controls::widget::TextInput;

/// A [`TextInput`] whose edits its owner writes to the string under `key`.
pub struct OwnedText {
    input: TextInput,
    key: &'static str,
    committed: Option<Vec<ChangeHash>>,
}

impl OwnedText {
    /// Own the string under `key`, edited through `input`.
    pub fn new(key: &'static str, input: TextInput) -> Self {
        Self {
            input,
            key,
            committed: None,
        }
    }

    fn publish(&mut self, doc: &mut tilo_ui_base::widget::Edits<'_>, root: &ObjId) {
        let Some(text) = self.input.take_dirty() else {
            return;
        };
        if tilo_ui_base::doc::read_str_or_text(doc.doc(), root, self.key).as_deref()
            == Some(text.as_str())
        {
            return;
        }
        #[derive(Debug, serde::Serialize)]
        struct WriteText {
            root: ObjId,
            key: String,
            text: String,
        }
        impl tilo_actions::Action for WriteText {
            fn apply(&self, doc: &mut tilo_actions::Doc) -> Result<(), tilo_actions::ActionError> {
                tilo_ui_base::doc::put_text_diffed(doc, &self.root, &self.key, &self.text);
                Ok(())
            }
        }
        let mut host = crate::local_dispatch::LocalDispatch::new();
        host.apply(
            doc,
            "test.owned-text.write",
            &WriteText {
                root: root.clone(),
                key: self.key.into(),
                text,
            },
            tilo_actions::ActionContext::default(),
        )
        .unwrap();
        if let Some(before) = host.take_committed() {
            self.committed.get_or_insert(before);
        }
        self.show(doc.doc(), root);
    }

    fn show(&mut self, doc: &AutoCommit, root: &ObjId) {
        match doc.get(root, self.key) {
            Ok(Some((Value::Object(ObjType::Text), obj))) => self.input.bind_text(obj),
            Ok(Some((Value::Scalar(value), _))) => {
                self.input.clear_text_binding();
                if let Some(text) = value.as_str()
                    && text != self.input.value()
                {
                    self.input.set_text(text);
                }
            }
            _ => self.input.clear_text_binding(),
        }
    }
}

impl tilo_ui_base::widget::Decorator for OwnedText {
    type Inner = TextInput;

    tilo_ui_base::provides!(dyn tilo_ui_base::widget::undo_access::CommittedActions; inner = input);

    fn inner(&self) -> &TextInput {
        &self.input
    }

    fn inner_mut(&mut self) -> &mut TextInput {
        &mut self.input
    }

    fn sync(&mut self, state: &AppModel, path: &ModelPath) {
        {
            let (doc, root) = tilo_ui_base::doc::document_ref(state, path);
            self.show(doc, root);
        }
        self.input.sync(state, path);
    }

    fn handle_event(&mut self, event: &winit::event::WindowEvent, ctx: &mut EventCtx<'_>) {
        self.input.handle_event(event, ctx);
        self.publish(&mut ctx.state, ctx.path);
    }

    fn perform_action(
        &mut self,
        action: &tilo_ui_base::a11y::Action,
        key_path: &[u64],
        state: &mut tilo_ui_base::widget::Edits<'_>,
        path: &ModelPath,
    ) -> bool {
        let performed = self.input.perform_action(action, key_path, state, path);
        let (doc, root) = tilo_ui_base::doc::document(state, path);
        self.publish(doc, root);
        performed
    }
}

impl tilo_ui_base::widget::undo_access::CommittedActions for OwnedText {
    fn take_committed_action(&mut self) -> Option<Vec<ChangeHash>> {
        self.committed.take()
    }
}
