import AssistantCore
import SwiftUI

/// The one line under the newest message while a turn is at work: what the assistant does now,
/// how long the turn has gone on, and how many steps it has taken. Each step takes the place
/// of the one before; the line never grows into a list. A press opens the steps so far over
/// it, each one line, the newest next to it, and a press closes them: the line keeps its place
/// at the foot, under the hand that pressed it. Opened, the steps stand no taller than `tallest`:
/// past it they scroll in a part of their own, so what stood above the line stays in sight.
/// While the reply's own words come the line says nothing: the reply says it. Where nothing
/// says what the turn does, the line says that an answer is being written, as it always did.
struct TurnLine: View {
    let turn: Message.Turn?
    @Binding var open: Bool
    /// How tall the opened steps may stand before they scroll in a part of their own: no bound
    /// where what shows of the conversation is not known yet.
    let tallest: CGFloat
    @Environment(\.wording) private var wording
    @Environment(\.accessibilityReduceMotion) private var reduced
    /// Where the steps were opened and where they were left. The conversation draws the line anew
    /// for every piece that comes, and a part that is drawn anew is asked for its end before it is
    /// laid out: that ask, and only that ask, is not the person resting the steps.
    @State private var place = TurnSteps.Place()

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            if let turn, !turn.steps.isEmpty {
                if open { TurnSteps(steps: turn.steps, tallest: tallest, place: $place) }
                Button {
                    place = TurnSteps.Place()
                    withAnimation(reduced ? nil : .easeOut(duration: Motion.base)) { open.toggle() }
                } label: {
                    line.contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .allowsHitTesting(!givesWay)
                .accessibilityHidden(givesWay)
                .accessibilityHint(open ? AssistantWords.hideSteps.said : AssistantWords.showSteps.said)
            } else {
                line
            }
        }
        // The steps' part and the line are each told as their own: the line keeps its own place
        // for whoever reads the window without seeing it, also while its steps stand open over it.
        .accessibilityElement(children: .contain)
        .font(.small12)
        .foregroundStyle(Token.ink3)
        // A turn of its own begins: the steps the person scrolled of the last one are not these.
        .onChange(of: turn?.steps.first?.id) { place = TurnSteps.Place() }
    }

    static func givesWay(for turn: Message.Turn?, open: Bool) -> Bool {
        guard let turn, !open, case .writing = turn.now else { return false }
        return !turn.steps.contains { $0.outcome == .going }
    }

    private var givesWay: Bool { Self.givesWay(for: turn, open: open) }

    private var line: some View {
        #if os(macOS)
        HStack(spacing: 8) {
            RosterTile(thinks ? .thinking : .working, size: .x)
            let hasSteps = turn?.steps.isEmpty == false
            let namedStep: Bool = if case .step(.some)? = turn?.now { true } else { false }
            Text(hasSteps || !namedStep ? "\(doing)…" : doing)
                .foregroundStyle(RosterColor.ink2).lineLimit(1).truncationMode(thinks ? .head : .tail)
            if let turn {
                if hasSteps {
                    TimelineView(.periodic(from: turn.began, by: 1)) { clock in
                        Text("· \(Self.said(clock.date.timeIntervalSince(turn.began)))").monospacedDigit().fixedSize()
                    }
                    Text("· \(AssistantWords.counted(turn.steps.count, one: .stepOne, many: .stepMany))").fixedSize()
                    RosterIcon(open ? "i-cd" : "i-cr", size: 12)
                } else {
                    let elapsed = max(0, wording.now.timeIntervalSince(turn.began))
                    let units: Set<Duration.UnitsFormatStyle.Unit> = elapsed >= 60 ? [.minutes] : [.seconds]
                    let time = Duration.seconds(elapsed).formatted(.units(allowed: units, width: .abbreviated).locale(wording.locale))
                    Text("· \(time)").monospacedDigit().fixedSize()
                }
            }
        }
        .font(.system(size: 12.5)).lineHeight(.exact(points: 18)).foregroundStyle(RosterColor.ink3)
        .accessibilityElement(children: .combine).opacity(givesWay ? 0 : 1).accessibilityHidden(givesWay)
        #else
        HStack(spacing: 5) {
            Text("\(doing)…").lineLimit(1).truncationMode(thinks ? .head : .tail)
            if let turn {
                Text("·").accessibilityHidden(true)
                // Only these digits are drawn anew each second.
                TimelineView(.periodic(from: turn.began, by: 1)) { clock in
                    Text(TurnLine.said(clock.date.timeIntervalSince(turn.began))).monospacedDigit().fixedSize()
                }
                if !turn.steps.isEmpty {
                    Text("·").accessibilityHidden(true)
                    Text(AssistantWords.counted(turn.steps.count, one: .stepOne, many: .stepMany)).fixedSize()
                    // The sign that the line opens: it points to where the steps stand once they do.
                    Text("›").rotationEffect(.degrees(open ? -90 : 0)).accessibilityHidden(true)
                }
            }
        }
        .accessibilityElement(children: .combine)
        .opacity(givesWay ? 0 : 1)
        .accessibilityHidden(givesWay)
        #endif
    }

    /// How long a turn has gone on, as a clock says it: minutes and seconds, and hours once there
    /// are any, in the language the line's own words are in.
    static func said(_ gone: TimeInterval, in language: Locale = AssistantWords.language) -> String {
        let seconds = Duration.seconds(Int(max(0, gone)))
        return seconds.formatted(.time(pattern: gone < 3600 ? .minuteSecond : .hourMinuteSecond).locale(language))
    }

    /// Whether the line shows what a model thinks: then the end of it is what shows.
    private var thinks: Bool {
        if case .thinking(let words)? = turn?.now { !words.isEmpty } else { false }
    }

    private var doing: String {
        switch turn?.now {
        case nil: AssistantWords.answering.said
        case .writing?: turn?.steps.last(where: { $0.outcome == .going }).map { Self.humanize($0.words) } ?? AssistantWords.answering.said
        case .thinking(let words)?: words.isEmpty ? AssistantWords.thinking.said : words
        case .step(let words)?: words.map(Self.humanize) ?? AssistantWords.atWork.said
        }
    }

    private static let toolVerbs: [String: String] = [
        "tilo": "Working", "tilo_ls": "Looking through workspace", "tilo_read": "Reading", "tilo_get": "Reading",
        "tilo_do": "Taking action", "tilo_find": "Searching", "tilo_link": "Linking", "tilo_view": "Opening view",
        "tilo_watch": "Watching", "tilo_status": "Checking status", "answer_with_view": "Building overview",
        "answer_with_document": "Sharing document", "web_search": "Searching the web", "web_fetch": "Reading web page",
    ]

    static func humanize(_ raw: String) -> String {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return AssistantWords.atWork.said }
        let head: String, detail: String?
        if let colon = trimmed.firstIndex(of: ":") {
            head = String(trimmed[..<colon]).trimmingCharacters(in: .whitespacesAndNewlines)
            detail = cleanDetail(String(trimmed[trimmed.index(after: colon)...]))
        } else if let blank = trimmed.firstIndex(where: \.isWhitespace) {
            guard let mapped = mappedToolVerb(for: String(trimmed[..<blank])) else { return trimmed }
            return cleanDetail(String(trimmed[blank...])).map { "\(mapped): \($0)" } ?? mapped
        } else {
            (head, detail) = (trimmed, nil)
        }
        if let mapped = mappedToolVerb(for: head) { return detail.map { "\(mapped): \($0)" } ?? mapped }
        guard !head.isEmpty, !head.contains(where: \.isWhitespace),
              head.contains("_") || head.contains(".") || head.first?.isUppercase != true
        else { return trimmed }
        return detail.map { "\(AssistantWords.atWork.said): \($0)" } ?? AssistantWords.atWork.said
    }

    private static func mappedToolVerb(for token: String) -> String? {
        let lowered = token.lowercased()
        if let direct = toolVerbs[lowered] { return direct }
        guard !lowered.contains(where: \.isWhitespace) else { return nil }
        return toolVerbs.first { lowered.hasSuffix(".\($0.key)") || lowered.hasSuffix("/\($0.key)") || lowered.hasSuffix("__\($0.key)") }?.value
    }

    private static func cleanDetail(_ raw: String) -> String? {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty, !trimmed.hasPrefix("{"), !trimmed.hasPrefix("["), mappedToolVerb(for: trimmed) == nil else { return nil }
        return trimmed
    }
}

struct TurnSteps: View {
    let steps: [Message.Turn.Step]
    let tallest: CGFloat
    @Binding var place: Place
    @Environment(\.accessibilityReduceMotion) private var reduced

    struct Place: Equatable { var on: Message.Turn.Step.ID?; var moved = false }
    private struct Resting: Equatable { var laidOut, rests: Bool }

    var body: some View {
        ScrollViewReader { reader in
            ScrollView { TurnStepList(steps: steps).frame(maxWidth: .infinity, alignment: .leading) }
                .defaultScrollAnchor(.bottom)
                .frame(maxHeight: tallest).fixedSize(horizontal: false, vertical: true)
                .onScrollGeometryChange(for: Resting.self) { place in
                    Resting(laidOut: place.containerSize.height > 0, rests: place.contentSize.height - place.visibleRect.maxY <= 2)
                } action: { was, now in
                    if was.laidOut, now.laidOut, was.rests != now.rests { place.moved = !now.rests }
                }
                .onAppear { place.on = steps.last?.id }
                .onChange(of: steps.last?.id) { _, newest in
                    guard !place.moved, place.on != newest else { return }
                    place.on = newest
                    if let newest { withAnimation(reduced ? nil : .easeOut(duration: Motion.base)) { reader.scrollTo(newest, anchor: .bottom) } }
                }
        }
    }
}

struct TurnStepList: View {
    let steps: [Message.Turn.Step]

    var body: some View {
        VStack(alignment: .leading, spacing: 3) {
            ForEach(Array(steps.enumerated()), id: \.element.id) { index, step in
                HStack(spacing: 5) {
                    Text("\(index + 1)").monospacedDigit().foregroundStyle(Token.ink3.opacity(0.75)).frame(minWidth: 18, alignment: .trailing)
                    Text(TurnLine.humanize(step.words)).foregroundStyle(step.outcome == .going ? Token.ink2 : Token.ink3)
                        .lineLimit(1).truncationMode(.tail)
                    if let took = step.took {
                        Text("·").accessibilityHidden(true)
                        Text(Self.said(took)).monospacedDigit().fixedSize()
                    }
                    if step.outcome == .failed {
                        Text("·").accessibilityHidden(true)
                        Text(AssistantWords.stepFailed.said).foregroundStyle(Token.you).fixedSize()
                    }
                }
                .accessibilityElement(children: .combine).id(step.id)
            }
        }
    }

    static func said(_ took: TimeInterval, in language: Locale = AssistantWords.language) -> String {
        Duration.seconds(max(0, took)).formatted(.units(allowed: [.minutes, .seconds], width: .narrow,
                                                         fractionalPart: took < 10 ? .show(length: 1) : .hide).locale(language))
    }
}
