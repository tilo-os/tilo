#if os(macOS)
import AssistantCore
import SwiftUI

/// The Mac message field and the controls which act on its draft.
struct RosterComposer: View {
    let chat: Chat
    @Binding var text: String
    let placeholder: String
    let listening: Listening
    let attach: () -> Void
    let remove: (Draft.File) -> Void
    @Environment(AssistantModel.self) private var model
    @Environment(\.colorSchemeContrast) private var contrast
    @State private var focused = false

    private var draft: Draft { model.drafts[chat] ?? Draft(text: "") }

    private var fieldBorder: Color {
        if contrast == .increased { return focused ? RosterColor.accent : RosterColor.ink3 }
        return focused ? RosterColor.ink3.opacity(0.55) : RosterColor.border
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 3) {
            field
            controls
            if let problem = listening.problem {
                Text(problem)
                    .font(.system(size: 11.5)).foregroundStyle(RosterColor.ink3)
                    .padding(.horizontal, 6)
            }
        }
        .padding(.horizontal, Measure.rosterConversationGutter)
        .padding(.bottom, 7)
        .fixedSize(horizontal: false, vertical: true)
    }

    private var field: some View {
        let shape = RoundedRectangle(cornerRadius: 16, style: .circular)
        return VStack(alignment: .leading, spacing: 8) {
            if let answered = draft.answers {
                AnsweredLine(answered: answered, drop: { model.drafts[chat]?.answers = nil })
            }
            HStack(alignment: .bottom, spacing: 10) {
                ZStack(alignment: .topLeading) {
                    if text.isEmpty {
                        Text(placeholder)
                            .font(.system(size: 14)).foregroundStyle(RosterColor.ink3)
                            .lineLimit(1).frame(height: 22)
                            .allowsHitTesting(false).accessibilityHidden(true)
                    }
                    MarkdownField(text: $text, label: placeholder, focus: model.fieldCalls,
                                  sent: { model.conversation(chat).items },
                                  registerCancelStepping: { model.cancelFieldStepping = $0 },
                                  focusChanged: { focused = $0 }) {
                        model.send(in: chat)
                    }
                    .fixedSize(horizontal: false, vertical: true)
                    .offset(y: -FieldStyle.rise)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                sendButton
                    .padding(.vertical, -3)
            }
        }
        .padding(.leading, 16)
        .padding(.trailing, 12)
        .padding(.vertical, 13)
        .background {
            shape.fill(RosterColor.field)
                .rosterShadow(.field, cornerRadius: 16)
                .onTapGesture { model.focusComposer() }
        }
        .rosterLandmark("composer.field")
        .overlay {
            shape.strokeBorder(fieldBorder, lineWidth: focused && contrast == .increased ? 2 : 1)
                .allowsHitTesting(false)
        }
    }

    private var sendButton: some View {
        let stops = draft.isEmpty && model.conversation(chat).isAnswering
        let enabled = stops || !draft.isEmpty
        let label = (stops ? AssistantWords.stop : AssistantWords.send).said
        return Button {
            if stops { model.stopAnswering(in: chat) } else { model.send(in: chat) }
        } label: {
            ZStack {
                Circle().fill(enabled ? RosterColor.btn : RosterColor.tile)
                if stops {
                    RoundedRectangle(cornerRadius: 2, style: .circular)
                        .fill(RosterColor.btnInk).frame(width: 10, height: 10)
                } else {
                    RosterIcon("i-up", size: 16, strokeWidth: 2.2)
                        .foregroundStyle(enabled ? RosterColor.btnInk : RosterColor.ink3)
                }
            }
            .frame(width: 28, height: 28)
            .contentShape(Circle())
        }
        .buttonStyle(RosterSendButtonStyle())
        .rosterLandmark("composer.send")
        .disabled(!enabled)
        .accessibilityLabel(label)
        .help(label)
    }

    private var controls: some View {
        ViewThatFits(in: .horizontal) {
            HStack(spacing: 2) {
                toolbarButtons
                if !draft.files.isEmpty {
                    HStack(spacing: 6) { attachments }.padding(.leading, 6)
                }
                Spacer(minLength: 0)
                if !text.isEmpty { hint }
            }
            VStack(alignment: .leading, spacing: 4) {
                HStack(spacing: 2) {
                    toolbarButtons
                    Spacer(minLength: 0)
                    if !text.isEmpty {
                        ViewThatFits(in: .horizontal) { hint; Color.clear.frame(width: 0, height: 0) }
                    }
                }
                if !draft.files.isEmpty {
                    Flow(spacing: 6, lineSpacing: 4) { attachments }
                }
            }
        }
        .padding(.horizontal, 3)
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    @ViewBuilder private var toolbarButtons: some View {
        tool("i-plus", label: AssistantWords.attach.said, action: attach)
        tool("i-mic", label: (listening.isOn ? AssistantWords.stopDictating : AssistantWords.dictate).said,
             active: listening.isOn) { listening.toggle(into: $text) }
    }

    private func tool(_ icon: String, label: String, active: Bool = false, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            RosterIcon(icon)
                .foregroundStyle(active ? RosterColor.accent : RosterColor.ink2)
                .frame(width: 28, height: 28)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain).frame(height: 26)
        .accessibilityLabel(label).help(label)
    }

    private var hint: some View {
        Text(AssistantWords.fieldHint.said)
            .font(.system(size: 11.5)).foregroundStyle(RosterColor.ink3)
            .lineLimit(1).padding(.trailing, 8)
            .accessibilityLabel(AssistantWords.fieldHint.said.spoken)
    }

    private var attachments: some View {
        ForEach(draft.files) { file in
            HStack(spacing: 6) {
                RosterIcon("i-file", size: 14).foregroundStyle(RosterColor.ink2)
                    .accessibilityHidden(true)
                Text(file.name)
                    .font(.roster(size: 12, weight: 500)).foregroundStyle(RosterColor.ink)
                    .lineLimit(1).truncationMode(.middle)
                Button { remove(file) } label: {
                    RosterIcon("i-x", size: 12).foregroundStyle(RosterColor.ink3)
                        .contentShape(Rectangle().inset(by: -3))
                }
                .buttonStyle(.plain)
                .accessibilityLabel(AssistantWords.removeFile.said(["name": file.name]))
            }
            .padding(.leading, 7).padding(.trailing, 5)
            .frame(height: 24)
            .background(RosterColor.bubble, in: RoundedRectangle(cornerRadius: 7, style: .circular))
        }
    }
}

private struct RosterSendButtonStyle: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View {
        // The field supplies both enabled and disabled colors.
        configuration.label.opacity(configuration.isPressed ? 0.8 : 1)
    }
}
#endif
