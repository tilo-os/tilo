#if os(macOS)
import AssistantCore
import SwiftUI

struct MacLearningCard: View {
    let learning: MacLearning
    @Environment(AssistantModel.self) private var model
    @FocusState private var cancelFocused: Bool

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            switch learning {
            case .idle: EmptyView()
            case .offered(let review):
                TimelineView(.explicit([Date.now, review.expires])) { tick in
                    if tick.date >= review.expires {
                        message(.learnExpiredTitle, .learnExpired)
                    } else {
                        offer(review)
                    }
                }
                .id(review.id)
                .onDisappear { model.source.cancelMacLearning(review) }
            case .submitting: message(.learnSubmitting, .learnWaiting, busy: true)
            case .consumed: message(.learnConsumedTitle, .learnConsumed)
            case .legacyPage: message(.learnLegacyTitle, .learnLegacy)
            case .held(let reason):
                let (heading, detail) = reason.words
                message(heading, detail)
            case .uncertain: message(.learnUnknown, .learnUncertain)
            }
        }
        .font(.small125).lineHeight(.exact(points: 18)).foregroundStyle(Token.ink2).fixedSize(horizontal: false, vertical: true)
        .onChange(of: learning, initial: true) { previous, current in
            let (heading, detail): (AssistantWords, AssistantWords)
            switch current {
            case .held(let reason) where previous != current: (heading, detail) = reason.words
            case .legacyPage: (heading, detail) = (.learnLegacyTitle, .learnLegacy)
            default: return
            }
            AccessibilityNotification.Announcement("\(heading.said). \(detail.said)").post()
        }
    }

    private func title(_ text: AssistantWords) -> some View {
        Text(text.said).font(.tilo(15, .semibold)).foregroundStyle(Token.ink)
            .lineHeight(.exact(points: 20)).accessibilityAddTraits(.isHeader)
    }

    @ViewBuilder private func message(_ heading: AssistantWords, _ detail: AssistantWords, busy: Bool = false) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack(spacing: 8) {
                if busy { ProgressView().controlSize(.small) }
                title(heading)
            }
            Text(detail.said)
            if learning == .uncertain { Text(AssistantWords.learnResult.said) }
        }
        Button(AssistantWords.checkAssistant.said) { model.refreshMacContextStatus() }
            .buttonStyle(BoxButtonStyle(isMain: true)).disabled(busy)
    }

    private func offer(_ review: MacLearningReview) -> some View {
        let version = ["version": review.generation]
        return VStack(alignment: .leading, spacing: 14) {
            VStack(alignment: .leading, spacing: 4) {
                title(.learnOffer)
                Text((review.retryFailedProfile ? AssistantWords.learnFailedProfile : .learnVerified).said(version))
                    .frame(minHeight: 36, alignment: .leading)
            }
            details(review)
            VStack(alignment: .leading, spacing: 4) {
                Text((review.sources.contains(.notes) ? AssistantWords.learnNotesScope : .learnScope).said)
                Text(review.costWarning.said).foregroundStyle(Token.ink)
            }
            HStack(spacing: 10) {
                Spacer(minLength: 0)
                Button(AssistantWords.cancel.said) { model.source.cancelMacLearning(review) }
                    .buttonStyle(BoxButtonStyle()).focusable(interactions: .edit).focused($cancelFocused)
                    .keyboardShortcut(.cancelAction)
                    .onKeyPress(.space) {
                        guard cancelFocused else { return .ignored }
                        model.source.cancelMacLearning(review)
                        return .handled
                    }
                Button(AssistantWords.learnApprove.said(version)) {
                    Task { await model.source.approveMacLearning(review) }
                }
                .buttonStyle(BoxButtonStyle()).onKeyPress(.return) { .handled }
                .overlay {
                    RoundedRectangle(cornerRadius: 8, style: .continuous)
                        .strokeBorder(Token.ink2, lineWidth: 1).allowsHitTesting(false)
                }
            }.lineHeight(.exact(points: 17)).frame(minHeight: 30)
        }.task { cancelFocused = true }
    }

    private func details(_ review: MacLearningReview) -> some View {
        let language = AssistantWords.language
        return VStack(alignment: .leading, spacing: 4) {
            HStack(alignment: .top, spacing: 16) {
                row(.learnSaved, review.recorded.formatted(.dateTime.day().month().year().hour().minute().second().timeZone().locale(language)))
                row(.learnParts, String(review.parts), width: 62).frame(width: 168, alignment: .leading)
            }
            row(.learnSources, review.sources.map { source in
                switch source {
                case .notes: AssistantWords.learnNotes.said
                case .calendar: AssistantWords.learnCalendar.said
                default: source.label
                }
            }.joined(separator: ", "))
            HStack(alignment: .top, spacing: 0) {
                row(.model, review.model)
                row(.learnDestination, review.destination, width: 100)
            }
            HStack(alignment: .top, spacing: 0) {
                row(.learnCap, review.limitText)
                row(.learnExpiry, review.expires.formatted(.dateTime.day().month().hour().minute().timeZone().locale(language)), width: 100)
            }
        }
    }

    private func row(_ key: AssistantWords, _ value: String, width: CGFloat = 116) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 0) {
            Text(key.said).frame(width: width, alignment: .leading)
            Text(verbatim: value).font(.tilo(12.5, .medium)).foregroundStyle(Token.ink)
        }
        .frame(maxWidth: .infinity, minHeight: 18, alignment: .leading)
        .accessibilityElement(children: .combine)
    }
}

private extension MacLearningReview {
    var limitText: String {
        switch limit {
        case .daily(let micros):
            (Decimal(micros) / 1_000_000).formatted(.currency(code: "USD").presentation(.isoCode)
                .precision(.fractionLength(2...6)).locale(AssistantWords.language))
        case .unmetered: AssistantWords.learnNoLimit.said
        }
    }

    var costWarning: AssistantWords {
        switch limit {
        case .daily: .learnCost
        case .unmetered: retryFailedProfile ? .learnUnmeteredRetryCost : .learnUnmeteredCost
        }
    }
}

private extension MacAnalysisHold {
    var words: (AssistantWords, AssistantWords) {
        switch self {
        case .unavailable: (.learnHeldTitle, .learnHeld)
        case .unverifiedUpload: (.learnUnverifiedTitle, .learnUnverified)
        case .deltaUpload: (.learnDeltaTitle, .learnDelta)
        case .withdrawn: (.learnWithdrawnTitle, .learnWithdrawn)
        case .paused: (.learnPausedTitle, .learnPaused)
        case .changed: (.learnChangedTitle, .learnChanged)
        case .expired: (.learnExpiredTitle, .learnExpiredStatus)
        case .incomplete: (.learnIncompleteTitle, .learnIncomplete)
        case .budget: (.learnBudgetTitle, .learnBudget)
        case .alreadyAttempted: (.learnConsumedTitle, .learnAlreadyAttempted)
        case .spendLimitRequired: (.learnLimitTitle, .learnLimit)
        }
    }
}
#endif
