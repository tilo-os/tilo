//! The shared surface of an [`ActionProposal`]: what it would change, what it sends, which model
//! answers, and the decision.

use std::cell::RefCell;
use std::rc::Rc;

use super::{ActionProposal, DiffTag, MAX_DIFF_LINES, ProposalDecision, ProposalTarget, titled};
use tilo_ui_base::i18n::ArgValue;
use tilo_ui_base::tokens::TextRole;
use tilo_ui_controls::{widget::Button, widget::ButtonRole, widget::Column, widget::Text};

pub struct ActionProposalView<R: tilo_resource::Resource> {
    proposal: ActionProposal,
    target: ProposalTarget<R>,
    sheet: Column,
    decision: Option<ProposalDecision>,
}

impl<R: tilo_resource::Resource> ActionProposalView<R> {
    #[must_use]
    pub fn new(proposal: ActionProposal, target: ProposalTarget<R>) -> Self {
        let mut sheet = Column::new().with_rhythm(tilo_ui_base::tokens::Rhythm::Related);
        let mut index = 0;
        let push = |sheet: Column, widget: Text, index: &mut usize| {
            let id = format!("proposal-{index}");
            *index = index.saturating_add(1);
            sheet.push(Box::new(widget.with_id(id)))
        };
        sheet = push(
            sheet,
            Text::new(&proposal.titled()).with_role(TextRole::Title),
            &mut index,
        );
        if let Some(note) = proposal.note.as_deref() {
            sheet = push(sheet, Text::new(note).with_role(TextRole::Body), &mut index);
        }
        let diff = proposal.change.diff();
        for line in diff.iter().take(MAX_DIFF_LINES) {
            sheet = push(sheet, diff_text(line), &mut index);
        }
        let left_out = diff.len().saturating_sub(MAX_DIFF_LINES);
        if left_out > 0 {
            sheet = push(
                sheet,
                Text::with_args(
                    "proposal-diff-more",
                    &[(
                        "count",
                        ArgValue::from(i64::try_from(left_out).unwrap_or(i64::MAX)),
                    )],
                ),
                &mut index,
            );
        }
        sheet = push(
            sheet,
            Text::new(&proposal.model.placed()).with_role(TextRole::Caption),
            &mut index,
        );
        for part in proposal
            .context
            .instruction
            .iter()
            .chain(&proposal.context.parts)
        {
            sheet = push(
                sheet,
                Text::new(&part.titled()).with_role(TextRole::Caption),
                &mut index,
            );
            sheet = push(
                sheet,
                Text::new(&part.text).with_role(TextRole::Code),
                &mut index,
            );
        }
        if let Some(refusal) = proposal.refusal() {
            sheet = push(
                sheet,
                Text::new(&refusal).with_role(TextRole::Caption),
                &mut index,
            );
        }
        Self {
            proposal,
            target,
            sheet,
            decision: None,
        }
    }

    pub fn proposal(&self) -> &ActionProposal {
        &self.proposal
    }

    pub fn decision(&self) -> Option<&ProposalDecision> {
        self.decision.as_ref()
    }

    pub fn accepted(&self) -> Option<super::ProposalAccept<R>> {
        matches!(self.decision, Some(ProposalDecision::Accept { .. }))
            .then(|| self.proposal.accept_action(self.target.clone()))
    }

    /// The action that writes what the person accepted, to submit through
    /// the app's own API — `cx.dispatcher().submit(...)` — as the record's
    /// one field edit: one change, one History row, one undo step. `Ok(None)`
    /// when nothing was accepted, so rejecting submits nothing at all.
    ///
    /// # Errors
    ///
    /// Why the answer cannot be written, when it cannot.
    pub fn invoke(&self) -> Result<Option<tilo_resource::Invoke<R>>, String> {
        match self.accepted() {
            Some(accept) => accept.invoke().map(Some),
            None => Ok(None),
        }
    }

    #[must_use]
    pub fn with_decisions(self, on_decision: impl FnMut(ProposalDecision) + 'static) -> Self {
        let changed = Rc::new(RefCell::new(on_decision));
        let change = self.proposal.change.clone();
        let accept = Button::new("proposal-accept", "proposal-accept")
            .role(ButtonRole::Primary)
            .with_enabled(self.proposal.refusal().is_none() && change.changes_anything())
            .on_click({
                let changed = Rc::clone(&changed);
                move || {
                    (*changed.borrow_mut())(ProposalDecision::Accept {
                        change: change.clone(),
                    });
                }
            });
        let reject = Button::new("proposal-reject", "proposal-reject").on_click(move || {
            (*changed.borrow_mut())(ProposalDecision::Reject);
        });
        let label = Text::new(&titled("proposal-decisions")).with_role(TextRole::Label);
        let sheet = self
            .sheet
            .push(Box::new(label))
            .push(Box::new(accept))
            .push(Box::new(reject));
        Self { sheet, ..self }
    }

    pub fn into_widget(mut self) -> Box<dyn tilo_ui_base::widget::Widget> {
        let sheet = std::mem::take(&mut self.sheet);
        Box::new(sheet)
    }
}

fn diff_text(line: &super::DiffLine) -> Text {
    let mark = match line.tag {
        DiffTag::Same => "  ",
        DiffTag::Added => "+ ",
        DiffTag::Removed => "- ",
    };
    let mut text = Text::new(&format!("{mark}{}", line.text)).with_role(TextRole::Code);
    if line.tag != DiffTag::Same {
        text = text.strong();
    }
    text
}
