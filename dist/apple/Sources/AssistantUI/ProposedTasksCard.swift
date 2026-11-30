import AssistantCore
import SwiftUI

enum ProposedTasksCopy {
    static func startLabel(selected: Int, total: Int) -> String {
        selected == 1 ? AssistantWords.startProposedOne.said : (selected > 1 && selected < total ? AssistantWords.startProposedCount.said(["count": String(selected)]) : AssistantWords.startProposedMany.said)
    }
}

struct ProposedTasksCard: View {
    @Environment(AssistantModel.self) private var model
    var body: some View {
        let count = model.proposals.count
        CardBox(name: AssistantWords.proposedForToday.said, note: AssistantWords.counted(count, one: .proposedCountOne, many: .proposedCountMany), emphasis: .waiting) {
            VStack(alignment: .leading, spacing: 0) {
                ForEach(Array(model.proposals.enumerated()), id: \.element.id) { i, p in ProposedTaskRow(proposal: p); if i < count - 1 { Hairline().padding(.vertical, 6) } }
            }
            HStack(spacing: 10) { StartProposalsButton(); Spacer(minLength: 0) }.padding(.top, 2)
        }
    }
}

struct ProposedTasksPanelSection: View {
    @Environment(AssistantModel.self) private var model
    var body: some View {
        let count = model.proposals.count
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 8) { Text(AssistantWords.proposed.said).foregroundStyle(Token.ink2); Text(String(count)).foregroundStyle(Token.ink3) }
                .font(.small125).padding(.top, 8).padding(.bottom, 2).accessibilityElement(children: .combine).accessibilityAddTraits(.isHeader)
            VStack(alignment: .leading, spacing: 8) {
                ForEach(Array(model.proposals.enumerated()), id: \.element.id) { i, p in ProposedTaskRow(proposal: p, compact: true); if i < count - 1 { Hairline() } }
                StartProposalsButton(fullWidth: true).padding(.top, 2)
            }.padding(12).background(Token.raised, in: RoundedRectangle(cornerRadius: Measure.cardRadius, style: .continuous))
        }
    }
}

private struct StartProposalsButton: View {
    var fullWidth = false; @Environment(AssistantModel.self) private var model
    var body: some View {
        let selected = model.selectedProposalCount
        Button { model.startSelectedProposals() } label: {
            HStack(spacing: 6) {
                if model.isStartingProposals { ProgressView().controlSize(.mini) }
                Text(model.isStartingProposals ? AssistantWords.startingProposed.said : ProposedTasksCopy.startLabel(selected: selected, total: model.proposals.count))
            }.frame(maxWidth: fullWidth ? .infinity : nil)
        }.buttonStyle(BoxButtonStyle(isMain: true)).disabled(selected == 0 || model.isStartingProposals)
    }
}

private struct ProposedTaskRow: View {
    let proposal: ProposedTask; var compact = false; @Environment(AssistantModel.self) private var model
    var body: some View {
        let checked = model.isProposalSelected(proposal.id)
        HStack(alignment: .top, spacing: 10) {
            Button { model.toggleProposal(proposal.id) } label: {
                HStack(alignment: .top, spacing: 10) {
                    ProposedCheckbox(checked: checked).padding(.top, 2)
                    VStack(alignment: .leading, spacing: 3) {
                        Flow(spacing: 6, lineSpacing: 4) {
                            Text(proposal.title).font(.tilo(compact ? 13.5 : 14, .medium)).foregroundStyle(checked ? Token.ink : Token.ink2).multilineTextAlignment(.leading).fixedSize(horizontal: false, vertical: true)
                            if proposal.isEvent { Tag(words: AssistantWords.proposedRecurring.said, surface: .content) }
                        }
                        if !proposal.why.isEmpty { Text(proposal.why).font(.small12).foregroundStyle(Token.ink2).multilineTextAlignment(.leading).fixedSize(horizontal: false, vertical: true) }
                    }.frame(maxWidth: .infinity, alignment: .leading)
                }.contentShape(Rectangle())
            }
            .buttonStyle(.plain).disabled(model.isStartingProposals)
            .accessibilityLabel("\(AssistantWords.selectProposal.said): \(proposal.title)").accessibilityHint(proposal.why).accessibilityAddTraits(checked ? .isSelected : [])
            Button { model.declineProposal(proposal.id) } label: { Glyph(.x, side: 11).foregroundStyle(Token.ink3).padding(.top, 4).contentShape(Rectangle().inset(by: -7)) }
                .buttonStyle(.plain).disabled(model.isStartingProposals)
                .accessibilityLabel("\(AssistantWords.dismissProposal.said): \(proposal.title)").tip(AssistantWords.dismissProposal.said)
        }.padding(.vertical, compact ? 2 : 4)
    }
}

private struct ProposedCheckbox: View {
    let checked: Bool
    var body: some View {
        let shape = RoundedRectangle(cornerRadius: 5, style: .continuous)
        ZStack {
            shape.fill(checked ? Token.on : Token.content).frame(width: 18, height: 18)
            if checked {
                Path { p in p.move(to: CGPoint(x: 4.5, y: 9.2)); p.addLine(to: CGPoint(x: 7.7, y: 12.4)); p.addLine(to: CGPoint(x: 13.5, y: 6.0)) }
                    .stroke(Token.onColour, style: StrokeStyle(lineWidth: 2, lineCap: .round, lineJoin: .round)).frame(width: 18, height: 18)
            } else { shape.strokeBorder(Token.line, lineWidth: 1.5).frame(width: 18, height: 18) }
        }.accessibilityHidden(true)
    }
}

struct ProposeTasksPromptButton: View {
    var compact = false; @Environment(AssistantModel.self) private var model
    var body: some View {
        Button { model.proposeTasksForToday() } label: {
            HStack(spacing: 6) {
                if model.isRequestingProposals { ProgressView().controlSize(.mini) }
                Text(model.isRequestingProposals ? AssistantWords.proposingTasks.said : AssistantWords.proposeTasksForToday.said)
            }
        }.buttonStyle(BoxButtonStyle(isMain: !compact)).disabled(model.isRequestingProposals)
    }
}
