#if os(macOS)
import AssistantCore
import SwiftUI

extension EventCard {
    /// Scheduled automations often arrive without an introductory message.
    var desktopDetail: String {
        if let settled { return CardActionCopy.eventSettledText(for: settled) }
        if let shown, !shown.isEmpty { return Markdown.plain(shown) }
        return text.isEmpty ? automation.summary : Markdown.plain(text)
    }
}

/// A review can only present the data and actions offered with this item.
/// Keep the general notice for mixed resources, extra actions and protected requests.
enum DesktopReview {
    case calendar
    case schedule(EventCard)
    case draft(LiveThing)
    case receipt

    init?(_ item: Item) {
        switch item.content {
        case .event(let event) where event.automation.sort == .scheduled:
            guard item.offers.count <= 2 else { return nil }
            let pending = event.answer == nil && event.settled == nil
            guard !pending || (item.offers.isEmpty && (1...2).contains(event.choices.count)) else { return nil }
            self = .schedule(event)
        case .message(let message) where message.author == .assistant:
            if item.calendarOnly, item.attachments.isEmpty, (1...2).contains(item.offers.count), message.keyFault == nil {
                self = .calendar
                return
            }
            guard message.live.count == 1, let mail = message.live.first, case .mail = mail.preview,
                  (1...3).contains(item.offers.count), message.keyFault == nil,
                  item.attachments.isEmpty || (item.attachments.count == 1 &&
                    item.attachments.first?.name == mail.preview?.attachmentName) else { return nil }
            self = .draft(mail)
        case .report where (1...2).contains(item.offers.count) && item.task != nil && item.activity == nil:
            self = .receipt
        default: return nil
        }
    }

    var width: CGFloat {
        switch self {
        case .receipt: 392
        case .draft, .calendar, .schedule: 568
        }
    }
}

struct DesktopReviewView: View {
    let layer: DesktopLayer
    let chat: Chat
    let item: Item
    let review: DesktopReview

    var body: some View {
        switch review {
        case .calendar:
            DesktopHeader(layer: layer, title: item.task?.title ?? "Calendar", back: layer.canGoBack)
            VStack(alignment: .leading, spacing: 16) {
                if let text = item.message?.text, !text.isEmpty {
                    RosterParagraph(words: text).desktopType(15, color: RosterColor.ink2).desktopStretch()
                }
                DesktopCalendarRows(layer: layer, events: item.live, review: true)
            }
            .padding(.horizontal, 21).padding(.top, 3).padding(.bottom, 18)
            actions { offers }
        case .schedule(let event):
            DesktopHeader(layer: layer, title: item.task?.title ?? "Schedule", back: layer.canGoBack)
            if event.answer == nil && event.settled == nil {
                VStack(alignment: .leading, spacing: 16) {
                    if !event.text.isEmpty {
                        RosterParagraph(words: event.text).desktopType(15, color: RosterColor.ink2).desktopStretch()
                    }
                    schedule(event, reviewing: true)
                }
                .padding(.horizontal, 21).padding(.top, 3).padding(.bottom, 18)
                actions {
                    ForEach(event.choices) { choice in
                        DesktopButton(CardActionCopy.eventChoiceTitle(for: choice), choice.isMain ? .primary : .plain) {
                            layer.respond(to: item, in: chat, choice: choice)
                        }.accessibilityHint(CardActionCopy.eventChoiceHint(for: choice) ?? "")
                    }
                }
            } else {
                Button {
                    layer.model.show(item.id, in: chat)
                    layer.expand()
                } label: { schedule(event, reviewing: false) }
                    .buttonStyle(DesktopPress(radius: 12))
                    .help("Review this schedule in Assistant")
                    .padding(.horizontal, 20).padding(.top, 5).padding(.bottom, 16)
                actions {
                    if item.offers.isEmpty { DesktopButton("Open Assistant", .secondary, action: layer.expand) }
                    offers
                }
            }
        case .draft(let mail):
            if case let .mail(to, address, subject, paragraphs, attachment) = mail.preview {
                DesktopHeader(layer: layer, title: subject.isEmpty ? mail.called : subject, back: layer.canGoBack, expands: true)
                VStack(alignment: .leading, spacing: 15) {
                    if let text = item.message?.text, !text.isEmpty {
                        RosterParagraph(words: text).desktopType(16, color: RosterColor.ink2)
                    }
                    VStack(alignment: .leading, spacing: 12) {
                        HStack(spacing: 9) {
                            DesktopIcon("mail", 17).foregroundStyle(RosterColor.ink2)
                            Text(verbatim: [to, address].filter { !$0.isEmpty }.joined(separator: " · "))
                                .desktopType(15, .medium).desktopStretch()
                            Text("Draft").desktopType(13, color: DesktopStyle.dim)
                        }.frame(minHeight: 22)
                        DesktopLine(inset: 0)
                        Text(verbatim: paragraphs.joined(separator: "\n\n")).desktopType(15).textSelection(.enabled)
                        if let attachment {
                            if let file = item.attachments.first {
                                Button { layer.openFile(file, in: chat) } label: { chip(attachment) }
                                    .buttonStyle(DesktopPress(radius: 7)).disabled(layer.busy)
                                    .help("Quick Look")
                            } else {
                                chip(attachment)
                            }
                        }
                    }
                    .padding(.horizontal, 16).padding(.vertical, 15)
                    .background(DesktopStyle.object, in: RoundedRectangle(cornerRadius: 12))
                }
                .padding(.horizontal, 21).padding(.top, 5).padding(.bottom, 16)
                actions {
                    if item.offers.count == 1 {
                        DesktopButton("Not now", action: layer.back)
                        DesktopButton("Open in Mail", .secondary) { layer.openInWindow(mail) }
                    } else {
                        OpenLiveWindowButton(layer: layer, thing: mail)
                    }
                    offers
                }
            }
        case .receipt:
            DesktopHeader(layer: layer, title: item.task?.title ?? "Update", back: layer.canGoBack,
                          compact: true, mark: "circle-check")
            Text(item.said).desktopType(16, color: RosterColor.ink2).desktopStretch()
                .padding(.horizontal, 20).padding(.bottom, 16)
            actions { offers }
        }
    }

    private func chip(_ name: String) -> some View {
        HStack(spacing: 7) {
            DesktopIcon(Attachment.desktopSymbol(name: name), 15).foregroundStyle(RosterColor.ink2)
            Text(verbatim: name).desktopType(13, .medium, color: RosterColor.ink2)
        }
        .padding(.horizontal, 9).frame(minHeight: 30)
        .background(DesktopStyle.wash, in: RoundedRectangle(cornerRadius: 7))
    }

    private func schedule(_ event: EventCard, reviewing: Bool) -> some View {
        HStack(spacing: 12) {
            if reviewing {
                DesktopIcon("calendar", 20).foregroundStyle(RosterColor.ink2)
            } else {
                let active = event.settled == nil && event.automation.isOn
                DesktopIcon(active ? "calendar-check" : "calendar", 22)
                    .foregroundStyle(active ? DesktopStyle.confirmed : RosterColor.ink2)
                    .frame(width: 42, height: 42)
                    .background(DesktopStyle.wash, in: RoundedRectangle(cornerRadius: 8))
            }
            VStack(alignment: .leading, spacing: 2) {
                Text(event.automation.title).desktopType(16, .semibold)
                Text(reviewing ? event.automation.summary : event.desktopDetail)
                    .desktopType(14, color: RosterColor.ink2)
                if reviewing, let next = event.automation.next {
                    Text(next, format: .dateTime.weekday().day().month().hour().minute())
                        .desktopType(14, color: RosterColor.ink2)
                }
                if reviewing, let shown = event.shown {
                    RosterParagraph(words: shown).desktopType(14, color: RosterColor.ink2)
                }
            }.desktopStretch()
            if !reviewing { DesktopIcon("cr", 18).foregroundStyle(DesktopStyle.dim) }
        }
        .padding(.horizontal, reviewing ? 15 : 13).padding(.vertical, 10)
        .frame(minHeight: 72)
        .background(DesktopStyle.object, in: RoundedRectangle(cornerRadius: 12))
    }

    private var offers: some View {
        ForEach(item.offers) { offer in
            let first = item.offers.count > 1 && offer.id == item.offers.first?.id
            let plain = first && (item.calendarOnly || item.offers.count > 2 || !item.offers.contains(where: \.isMain))
            DesktopButton(offer.title, offer.isMain ? .primary : plain ? .plain : .secondary) {
                layer.take(offer, for: item, in: chat)
            }
        }
    }

    private func actions<Buttons: View>(@ViewBuilder _ buttons: () -> Buttons) -> some View {
        HStack(spacing: 8) {
            if layer.busy { ProgressView().controlSize(.small) }
            Spacer(minLength: 0)
            ViewThatFits(in: .horizontal) {
                HStack(spacing: 8, content: buttons).fixedSize()
                VStack(alignment: .trailing, spacing: 8, content: buttons)
            }
        }
        .disabled(layer.busy)
        .padding(.horizontal, 18).padding(.top, 4).padding(.bottom, 16)
    }
}
#endif
