#if os(macOS)
import AppKit
import AssistantCore
import SwiftUI

/// The system owns the banner. This view appears only after the person opens it.
/// The source item is re-resolved for every update, including on another device.
struct DesktopNotice: View {
    let layer: DesktopLayer
    let id: Item.ID
    let chat: Chat

    private func context(_ item: Item) -> String {
        switch item.content {
        case .brief(let brief):
            if let date = brief.begins { return (item.task?.title ?? "Brief") + "  ·  " + date.formatted(date: .omitted, time: .shortened) }
            return item.task?.title ?? "Brief"
        case .reminder:
            let when = abs(item.at.timeIntervalSinceNow) < 60 ? "Now" :
                item.at.formatted(date: Calendar.current.isDateInToday(item.at) ? .omitted : .abbreviated, time: .shortened)
            return "Reminder  ·  " + when
        case .question: return item.task?.title ?? "Needs your input"
        case .event: return "Schedule"
        default: return item.task?.title ?? layer.title(of: chat)
        }
    }

    private func deciding(_ item: Item) -> Bool {
        guard case .question(let question) = item.content else { return false }
        return question.waits && !question.choices.isEmpty && item.offers.isEmpty
    }

    private func reminder(_ item: Item) -> Bool {
        if case .reminder = item.content { return true }
        return false
    }

    var body: some View {
        if let item = layer.notice(id, in: chat), let review = DesktopReview(item) {
            DesktopReviewView(layer: layer, chat: chat, item: item, review: review)
        } else if let item = layer.notice(id, in: chat) {
            DesktopHeader(layer: layer, title: context(item), back: layer.canGoBack, compact: true,
                          mark: reminder(item) ? "bell" : "tilo")
            VStack(alignment: .leading, spacing: 7) {
                switch item.content {
                case .brief(let brief):
                    Text(brief.title).desktopType(19, .semibold).frame(minHeight: 25)
                    RosterParagraph(words: brief.text).desktopType(15, color: RosterColor.ink2).frame(minHeight: 22)
                case .reminder(let words):
                    let title = item.notice ?? item.said
                    Text(title).desktopType(19, .semibold).frame(minHeight: 25)
                    if title != item.said {
                        RosterParagraph(words: words).desktopType(15, color: RosterColor.ink2).frame(minHeight: 22)
                    }
                case .question(let question):
                    let lines = question.text.split(maxSplits: 1, whereSeparator: \.isNewline)
                    Text(lines.first.map { Markdown.plain(String($0)) } ?? item.said)
                        .desktopType(19, .semibold).frame(minHeight: 25)
                    if lines.count > 1 {
                        RosterParagraph(words: String(lines[1])).desktopType(15, color: RosterColor.ink2).frame(minHeight: 22)
                    }
                    if question.waits && !question.choices.isEmpty {
                        DesktopChoices(layer: layer, chat: chat, item: item, question: question).padding(.top, 5)
                    } else if let choice = question.choices.first(where: { $0.id == question.answer }) {
                        Label(choice.title, systemImage: "checkmark").desktopType(15, .medium)
                    }
                case .secret, .connection:
                    Text("Finish this request in Assistant.").desktopType(17, .medium)
                case .message:
                    Text(item.said).desktopType(16)
                case .event(let event):
                    Text(item.said.isEmpty ? event.automation.title : item.said).desktopType(17, .medium)
                    if let shown = event.shown {
                        RosterParagraph(words: shown).desktopType(15, color: RosterColor.ink2)
                    }
                    if event.answer == nil && event.settled == nil {
                        ForEach(event.choices) { choice in
                            DesktopRow(icon: "calendar", title: CardActionCopy.eventChoiceTitle(for: choice),
                                       detail: CardActionCopy.eventChoiceHint(for: choice) ?? "") {
                                layer.respond(to: item, in: chat, choice: choice)
                            }.disabled(layer.busy)
                        }
                    }
                default: Text(item.said).desktopType(18, .medium)
                }
                DesktopResources(layer: layer, item: item, chat: chat)
                if item.offers.count > 1 {
                    ForEach(item.offers.dropFirst()) { offer in
                        DesktopRow(icon: "arrow-up-right", title: offer.title, detail: offer.by ?? "") {
                            layer.take(offer, for: item, in: chat)
                        }.disabled(layer.busy)
                    }
                }
            }.fixedSize(horizontal: false, vertical: true).desktopStretch()
                .padding(.horizontal, 21).padding(.top, 4).padding(.bottom, 17)
            if deciding(item) {
                HStack {
                    DesktopButton("Decide later", action: layer.dismiss)
                    Spacer(minLength: 0)
                    if layer.busy { ProgressView().controlSize(.small) }
                }
                .padding(.horizontal, 14).padding(.bottom, 12).disabled(layer.busy)
            } else {
                if !reminder(item) { DesktopLine() }
                HStack(spacing: 8) {
                    if layer.busy { ProgressView().controlSize(.small) }
                    Spacer(minLength: 0)
                    if let notice = NoticePlan.notice(for: item, in: chat),
                       notice.kind == .brief || notice.kind == .reminder {
                        DesktopButton("In 10 min") { layer.remindLater(item, in: chat) }
                    }
                    if let first = item.offers.first {
                        DesktopButton(first.title, .primary) { layer.take(first, for: item, in: chat) }
                    } else if reminder(item) {
                        DesktopButton("Done", .primary) {
                            layer.model.saw(item.id, in: chat)
                            layer.dismiss()
                        }
                    } else {
                        DesktopButton("Open Assistant", .secondary, action: layer.expand)
                    }
                }
                .disabled(layer.busy)
                .padding(.horizontal, reminder(item) ? 18 : 17)
                .padding(.top, reminder(item) ? 4 : 13)
                .padding(.bottom, reminder(item) ? 16 : 15)
            }
        } else {
            DesktopHeader(layer: layer, title: "Tilo", back: false, compact: true)
            DesktopEmpty(title: "This update is no longer available.", detail: "Open Assistant to see what’s current.")
            DesktopButton("Open Assistant", .primary, action: layer.expand).padding(.bottom, 18)
        }
    }
}

extension DesktopEntry {
    var headline: String {
        switch item.content {
        case .brief(let brief): return brief.title
        case .question(let question):
            return question.text.split(whereSeparator: \.isNewline).first.map { Markdown.plain(String($0)) } ?? item.said
        default: return item.notice ?? item.said
        }
    }

    var symbol: String {
        switch item.content {
        case .reminder: "bell"
        case .brief: item.desktopSymbol ?? "file-text"
        case .event: "calendar"
        default: item.desktopSymbol ?? (item.waits ? "message" : "circle-check")
        }
    }
}

struct DesktopUpdates: View {
    let layer: DesktopLayer

    var body: some View {
        let items = layer.updates
        let summary = layer.catchUp(beside: items)
        let waiting = layer.model.waiting
        let count = items.count + summary.count + (waiting > 0 ? 1 : 0)
        DesktopHeader(layer: layer, title: "While you worked", back: layer.canGoBack, compact: true)
        if count == 0 {
            DesktopEmpty(title: "You’re caught up", detail: "Briefs, reminders and quiet updates will appear here.")
        } else {
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 2) {
                    if waiting > 0 {
                        row("list-checks", waiting == 1 ? "One item needs you" : "\(waiting) items need you",
                            "Open tasks in Assistant") {
                            layer.model.showTasks(.active)
                            layer.dismiss()
                            layer.openAssistant()
                        }
                    }
                    ForEach(summary) { entry in
                        row("message", entry.line.words, entry.detail) {
                            if let id = entry.line.item, layer.notice(id, in: .main) != nil {
                                layer.model.saw(id, in: .main)
                                layer.go(.item(id, .main))
                            } else {
                                layer.model.putAwayStage()
                                layer.model.open(.main)
                                layer.dismiss()
                                layer.openAssistant()
                            }
                        }
                    }
                    ForEach(items) { entry in
                        let item = entry.item
                        let note = item.keptQuiet ?? item.task?.title ?? (item.waits ? "Waiting for you" : layer.title(of: entry.chat))
                        row(entry.symbol, entry.headline, note) {
                            layer.model.saw(item.id, in: entry.chat)
                            layer.go(.item(item.id, entry.chat))
                        }
                    }
                }.padding(.horizontal, 19)
            }.frame(height: min(CGFloat(count) * 59 - 2, 175)).padding(.bottom, 12)
        }
        DesktopLine()
        HStack {
            Button { layer.go(.notificationSettings) } label: {
                HStack(spacing: 8) {
                    DesktopIcon("settings", 15).foregroundStyle(RosterColor.ink2)
                    Text("Notifications").desktopType(13, .medium, color: RosterColor.ink2)
                }.frame(height: 34)
            }.buttonStyle(DesktopPress())
            Spacer()
            DesktopButton("Done", .secondary) { layer.finishReview(items) }
        }.padding(.horizontal, 20).frame(height: 56)
    }

    private func row(_ symbol: String, _ title: String, _ detail: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            HStack(spacing: 11) {
                DesktopIcon(symbol).foregroundStyle(RosterColor.ink2)
                VStack(alignment: .leading, spacing: 2) {
                    Text(verbatim: title).desktopType(15, .medium).lineLimit(1)
                    Text(verbatim: detail).desktopType(13, color: DesktopStyle.dim).lineLimit(1)
                }.desktopStretch()
                DesktopIcon("cr", 15).foregroundStyle(DesktopStyle.dim)
            }.frame(minHeight: 57).contentShape(Rectangle())
        }.buttonStyle(DesktopPress()).help(title)
    }
}
#endif
