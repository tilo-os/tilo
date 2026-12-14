#if os(macOS)
import AppKit
import AssistantCore
import SwiftUI

struct DesktopProblem: View {
    let layer: DesktopLayer

    var body: some View {
        if let message = layer.problem {
            HStack(spacing: 10) {
                Text(message).desktopType(14, color: RosterColor.ink2).lineLimit(4)
                    .fixedSize(horizontal: false, vertical: true).desktopStretch()
                DesktopTool(label: "Dismiss message", icon: "x", side: 28, size: 15, tone: .muted) {
                    layer.explanation = nil
                    layer.model.dismissProblem()
                }
            }.padding(.horizontal, 18).padding(.vertical, 12)
            DesktopLine()
        } else if layer.offline && layer.page == .live {
            HStack(spacing: 12) {
                DesktopIcon("wifi.slash", 18)
                VStack(alignment: .leading, spacing: 2) {
                    Text("You’re offline").desktopType(15, .medium)
                    Text("Your draft stays here while you reconnect.").desktopType(13, color: DesktopStyle.dim)
                }.desktopStretch()
                DesktopButton("Retry", .secondary, action: layer.model.retryConnection)
            }.padding(.horizontal, 18).frame(minHeight: 68)
            DesktopLine()
        } else if !layer.offline && layer.setupRequired && layer.page.hasField {
            HStack {
                Text(layer.model.person == nil ? "Connect your workspace to send messages." : "Finish setting up Tilo to send messages.")
                    .desktopType(14, color: RosterColor.ink2).desktopStretch()
                DesktopButton("Open Assistant", .secondary, action: layer.expand)
            }.padding(.horizontal, 16).frame(minHeight: 58)
            DesktopLine()
        }
    }
}

struct DesktopConversation: View {
    let layer: DesktopLayer
    let availableHeight: CGFloat

    var body: some View {
        let chat = layer.chat
        let all = layer.conversation.items
        let latest = all.last
        if layer.responding && layer.draft.isEmpty && layer.snapshot == nil &&
            latest.map(AssistantModel.isOwnMessage) == true && !layer.offline && !layer.model.isNotTakenUp(chat) {
            HStack(spacing: 12) {
                RosterPresenceMark(.mainWorking, size: 32).frame(width: 36)
                Text("Working…").desktopType(16).desktopStretch()
                DesktopButton("Stop", .secondary) { layer.model.stopAnswering(in: chat) }
            }.padding(.horizontal, 18).frame(height: 70)
        } else {
            DesktopHeader(layer: layer, title: layer.title(of: chat), expands: true)
            if all.isEmpty && !layer.responding {
                DesktopEmpty(title: "What’s on your mind?", detail: "Type a message or hold the shortcut to talk.")
            } else {
                ScrollViewReader { reader in
                    ScrollView {
                        LazyVStack(alignment: .leading, spacing: 15) {
                            ForEach(all) { item in
                                DesktopPiece(layer: layer, item: item, chat: chat)
                                    .id(item.id)
                            }
                            if layer.conversation.isAnswering {
                                HStack {
                                    RosterPresenceMark(.mainWorking, size: 22)
                                    Text("Working…").desktopType(14, color: RosterColor.ink2)
                                    Spacer()
                                    DesktopButton("Stop", .secondary) { layer.model.stopAnswering(in: chat) }
                                }
                            } else if layer.model.isNotTakenUp(chat) {
                                DesktopButton("Open chat in Assistant", .secondary, action: layer.expand)
                            }
                            Color.clear.frame(height: 1).id("end")
                        }.padding(.horizontal, 21).padding(.vertical, 5)
                    }
                    .defaultScrollAnchor(.bottom, for: .initialOffset)
                    .defaultScrollAnchor(.top, for: .alignment)
                    .onChange(of: latest?.id) { _, _ in reader.scrollTo("end", anchor: .bottom) }
                    .frame(height: min(261, max(90, availableHeight - 310)))
                }
            }
            DesktopLine()
            DesktopComposer(layer: layer)
        }
    }
}

struct DesktopPiece: View {
    let layer: DesktopLayer
    let item: Item
    let chat: Chat

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            if let task = item.task {
                HStack(spacing: 7) {
                    DesktopIcon("checklist", 16)
                    Text(task.title).desktopType(14, .medium).lineLimit(1)
                }
            }
            switch item.content {
            case .message(let message):
                if !message.text.isEmpty {
                    if message.author == .person {
                        Text(message.text).desktopType(16, .semibold).textSelection(.enabled).desktopStretch()
                    } else {
                        RosterParagraph(words: message.text).desktopType(16).lineSpacing(3)
                            .textSelection(.enabled).desktopStretch()
                    }
                }
                if let reference = message.windowReference { WindowReferenceView(reference: reference) }
                DesktopResources(layer: layer, item: item, chat: chat)
            case .question(let question):
                Text(item.said).desktopType(16, .semibold)
                if question.waits {
                    DesktopChoices(layer: layer, chat: chat, item: item, question: question)
                } else if let choice = question.choices.first(where: { $0.id == question.answer }) {
                    Text(choice.title).desktopType(14, color: RosterColor.ink2)
                }
            case .secret, .connection:
                DesktopRow(icon: "lock", title: "Continue in Assistant", detail: "Open the protected request") {
                    layer.model.show(item.id, in: chat)
                    layer.expand()
                }
            case .brief(let brief):
                Text(brief.title).desktopType(16, .semibold)
                RosterParagraph(words: brief.text).desktopType(15).lineSpacing(3).textSelection(.enabled)
                DesktopResources(layer: layer, item: item, chat: chat)
            case .event:
                DesktopRow(icon: "calendar", title: item.said, detail: "Review schedule") {
                    layer.go(.item(item.id, chat))
                }
            case .reminder:
                if let title = item.notice, title != item.said { Text(title).desktopType(16, .semibold) }
                Text(item.said).desktopType(16).lineSpacing(3).textSelection(.enabled)
            case .report:
                Text(item.said).desktopType(16).lineSpacing(3).textSelection(.enabled)
            }
            ForEach(item.offers) { offer in
                DesktopButton(offer.title, offer.isMain ? .primary : .secondary) {
                    layer.take(offer, for: item, in: chat)
                }.disabled(layer.busy)
            }
            if let failure = layer.model.failedSend(for: item.id) {
                Text(failure.reason).desktopType(14, color: RosterColor.ink2)
                HStack {
                    DesktopButton("Retry", .secondary) { layer.model.retrySend(item.id, in: chat) }
                    DesktopButton("Discard") { layer.model.dismissFailedSend(item.id, in: chat) }
                }
            }
        }.fixedSize(horizontal: false, vertical: true)
    }
}

struct DesktopRow: View {
    let icon: String
    let title: String
    let detail: String
    var minimumHeight: CGFloat = 52
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            HStack(spacing: 12) {
                DesktopIcon(icon, 18).frame(width: 20)
                VStack(alignment: .leading, spacing: 2) {
                    Text(title).desktopType(14, .medium).lineLimit(2)
                    if !detail.isEmpty { Text(detail).desktopType(13, color: DesktopStyle.dim).lineLimit(2) }
                }.desktopStretch()
                DesktopIcon("cr", 14)
            }
            .padding(.horizontal, 10).padding(.vertical, 9)
            .frame(minHeight: minimumHeight)
            .background(DesktopStyle.wash, in: RoundedRectangle(cornerRadius: 10))
        }.buttonStyle(DesktopPress(radius: 10))
    }
}

struct DesktopChoices: View {
    let layer: DesktopLayer
    let chat: Chat
    let item: Item
    let question: Question

    var body: some View {
        VStack(spacing: 7) {
            ForEach(question.choices) { choice in
                let lines = choice.title.split(maxSplits: 1, whereSeparator: \.isNewline)
                DesktopRow(icon: "doc.on.doc", title: lines.first.map(String.init) ?? choice.title,
                           detail: lines.dropFirst().first.map(String.init) ?? "",
                           minimumHeight: layer.nearMenu ? 61 : 52) {
                    layer.respond(to: item, in: chat, choice: choice)
                }.disabled(layer.busy)
            }
        }
    }
}
#endif
