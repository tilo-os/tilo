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
        } else if layer.offline && (layer.page == .live || layer.page.hasField) {
            HStack(spacing: 12) {
                DesktopIcon("cloud-off", 20).foregroundStyle(RosterColor.ink2)
                VStack(alignment: .leading, spacing: 1) {
                    Text("You’re offline").desktopType(15, .medium)
                    Text(layer.page.hasField && !layer.text.isEmpty ? "Your draft stays here while you reconnect." :
                            "Reconnect to your workspace to continue.").desktopType(13, color: DesktopStyle.dim)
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
    @State private var transcriptHeight: CGFloat = 261

    var body: some View {
        let chat = layer.chat
        let all = layer.conversation.items
        let latest = all.last
        let windowReply = all.count == 2 && all.first?.message?.windowReference != nil
        if let latest, all.count == 1, let offer = confirmation(latest) {
            receipt(latest, offer: offer)
        } else if all.count == 1 && layer.responding && layer.draft.isEmpty && layer.snapshot == nil &&
            latest.map(AssistantModel.isOwnMessage) == true && !layer.offline && !layer.model.isNotTakenUp(chat) {
            HStack(spacing: 12) {
                RosterPresenceMark(.mainWorking, size: 32).frame(width: 36)
                Text(latest?.task?.title ?? "Working…").desktopType(16, color: RosterColor.ink2)
                    .lineLimit(1).desktopStretch()
                DesktopButton("Stop", .secondary) { layer.model.stopAnswering(in: chat) }
            }.padding(.horizontal, 18).frame(height: 70)
        } else {
            DesktopHeader(layer: layer, title: layer.title(of: chat), expands: true)
            if all.isEmpty && !layer.responding {
                DesktopEmpty(title: "What’s on your mind?", detail: "Type a message or hold the shortcut to talk.")
            } else {
                ScrollViewReader { reader in
                    ScrollView {
                        LazyVStack(alignment: .leading, spacing: windowReply ? 15 : 14) {
                            ForEach(all) { item in
                                DesktopPiece(layer: layer, item: item, chat: chat, windowReply: windowReply)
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
                        }.padding(.horizontal, 21).padding(.top, 6).padding(.bottom, windowReply ? 4 : 2)
                    }
                    .defaultScrollAnchor(.bottom, for: .initialOffset)
                    .defaultScrollAnchor(.top, for: .alignment)
                    .onChange(of: latest?.id) { _, _ in reader.scrollTo("end", anchor: .bottom) }
                    .onScrollGeometryChange(for: CGFloat.self) { $0.contentSize.height.rounded(.up) } action: { _, height in
                        if height > 0 { transcriptHeight = min(height, 261) }
                    }
                    .frame(height: min(transcriptHeight, max(90, availableHeight - 310)))
                }
            }
            DesktopLine()
            DesktopComposer(layer: layer)
        }
    }

    /// A single confirmation keeps its own action next to the result. A longer
    /// conversation always retains its scrollback and uses the ordinary pieces.
    @ViewBuilder private func receipt(_ item: Item, offer: Offer) -> some View {
        let title = item.task?.title ?? layer.title(of: layer.chat)
        let action = DesktopButton(offer.title, .secondary) {
            layer.take(offer, for: item, in: layer.chat)
        }.disabled(layer.busy)
        if case .event(let event) = item.content, event.settled == .undone {
            HStack(spacing: 12) {
                DesktopIcon("tilo", 28)
                Text(item.said.isEmpty ? event.desktopDetail : item.said).desktopType(15, .medium).desktopStretch()
                action
                DesktopTool(label: "Dismiss", icon: "x", side: 28, size: 16, tone: .muted, action: layer.dismiss)
            }.padding(.horizontal, 18).frame(minHeight: 70)
        } else {
            if case .event(let event) = item.content {
                DesktopHeader(layer: layer, title: title, back: false, expands: true)
                HStack(spacing: 12) {
                    DesktopIcon("bell", 20).frame(width: 44, height: 44)
                        .background(DesktopStyle.wash, in: RoundedRectangle(cornerRadius: 8))
                    VStack(alignment: .leading, spacing: 2) {
                        Text(event.automation.title).desktopType(16, .semibold)
                        Text(event.desktopDetail).desktopType(14, color: RosterColor.ink2)
                    }.desktopStretch()
                    action
                }
                .padding(.horizontal, 12).padding(.vertical, 10).frame(minHeight: 74)
                .background(DesktopStyle.object, in: RoundedRectangle(cornerRadius: 12))
                .padding(.horizontal, 20).padding(.top, 5).padding(.bottom, 16)
            } else {
                DesktopHeader(layer: layer, title: title)
                HStack(spacing: 12) {
                    DesktopIcon("circle-check", 20).foregroundStyle(DesktopStyle.confirmed)
                    Text(item.said).desktopType(15, .medium).desktopStretch()
                    action
                }
                .padding(.horizontal, 12).frame(minHeight: 60)
                .background(DesktopStyle.object, in: RoundedRectangle(cornerRadius: 11))
                .padding(.horizontal, 21).padding(.top, 4).padding(.bottom, 18)
            }
            DesktopLine()
            DesktopComposer(layer: layer)
        }
    }

    private func confirmation(_ item: Item) -> Offer? {
        guard item.offers.count == 1, item.task != nil, layer.draft.isEmpty,
              layer.snapshot == nil, !layer.responding else { return nil }
        switch item.content {
        case .report where item.activity == nil: return item.offers.first
        case .event(let event) where event.automation.sort == .scheduled && (event.settled != nil || event.answer != nil):
            return item.offers.first
        default: return nil
        }
    }
}

struct DesktopPiece: View {
    let layer: DesktopLayer
    let item: Item
    let chat: Chat
    var windowReply = false

    var body: some View {
        VStack(alignment: .leading, spacing: windowReply ? 15 : item.live.isEmpty ? 8 : 14) {
            if let task = item.task {
                HStack(spacing: 7) {
                    DesktopIcon("list-checks", 16)
                    Text(task.title).desktopType(14, .medium).lineLimit(1)
                }
            }
            switch item.content {
            case .message(let message):
                if let reference = message.windowReference { WindowReferenceView(reference: reference, compact: true) }
                if !message.text.isEmpty {
                    if message.author == .person {
                        Text(message.text).desktopType(16, .semibold).textSelection(.enabled).desktopStretch()
                    } else {
                        RosterParagraph(words: message.text).desktopType(16, color: RosterColor.ink2)
                            .textSelection(.enabled).desktopStretch()
                    }
                }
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
                RosterParagraph(words: brief.text).desktopType(15).textSelection(.enabled)
                DesktopResources(layer: layer, item: item, chat: chat)
            case .event(let event):
                DesktopRow(icon: "calendar", title: item.said.isEmpty ? event.automation.title : item.said,
                           detail: "Review schedule") {
                    layer.go(.item(item.id, chat))
                }
            case .reminder:
                if let title = item.notice, title != item.said { Text(title).desktopType(16, .semibold) }
                Text(item.said).desktopType(16).textSelection(.enabled)
            case .report:
                if case .scheduled(let title, let detail) = item.activity {
                    DesktopRow(icon: "bell", title: title, detail: detail) {
                        layer.model.show(item.id, in: chat)
                        layer.expand()
                    }
                } else { Text(item.said).desktopType(16).textSelection(.enabled) }
            }
            ForEach(item.offers) { offer in
                if !offer.isMain && !item.live.isEmpty {
                    Button { layer.take(offer, for: item, in: chat) } label: {
                        HStack(spacing: 8) {
                            DesktopIcon(item.desktopSymbol ?? "message", 17).foregroundStyle(RosterColor.ink2)
                            DesktopLabel(offer.title, 14)
                            DesktopIcon("arrow-right", 14).foregroundStyle(RosterColor.ink2)
                        }.frame(minHeight: 31)
                    }.buttonStyle(DesktopPress()).disabled(layer.busy)
                } else {
                    DesktopButton(offer.title, offer.isMain ? .primary : .secondary) {
                        layer.take(offer, for: item, in: chat)
                    }.disabled(layer.busy)
                }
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
            HStack(spacing: 11) {
                DesktopIcon(icon).foregroundStyle(RosterColor.ink2)
                VStack(alignment: .leading, spacing: 1) {
                    Text(title).desktopType(14, .medium).lineLimit(2)
                    if !detail.isEmpty { Text(detail).desktopType(13, color: DesktopStyle.dim).lineLimit(2) }
                }.desktopStretch()
                DesktopIcon("cr", 16).foregroundStyle(RosterColor.ink2)
            }
            .padding(.horizontal, 12).padding(.vertical, 6)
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
        VStack(spacing: 8) {
            ForEach(question.choices) { choice in
                let lines = choice.title.split(maxSplits: 1, whereSeparator: \.isNewline)
                let icon = item.desktopSymbol ?? "file-text"
                DesktopRow(icon: icon, title: lines.first.map(String.init) ?? choice.title,
                           detail: lines.dropFirst().first.map(String.init) ?? "",
                           minimumHeight: layer.nearMenu ? 58 : 52) {
                    layer.respond(to: item, in: chat, choice: choice)
                }.disabled(layer.busy)
            }
        }
    }
}
#endif
