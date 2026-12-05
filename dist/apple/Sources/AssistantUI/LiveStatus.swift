import AssistantCore
import SwiftUI

@MainActor @Observable public final class OpenedTask {
    public var id: AssistantTask.ID?
    var last: AssistantTask.ID?
    var reviewing = false
    public init() {}
    public func open(_ task: AssistantTask.ID) { reviewing = false; last = task; id = task }
    func clear() {
        id = nil
        last = nil
        reviewing = false
    }
    func review(_ task: AssistantTask.ID) { reviewing = true; last = task; id = task }
    var isShown: Bool { get { id != nil } set { if !newValue { id = nil; reviewing = false } } }
}

extension AssistantTask.State {
    var named: AssistantWords {
        switch self { case .readyForReview: .readyForReview; case .needsInput: .needsInput; case .inProgress: .inProgress; case .upNext: .upNext; case .resolved: .resolved }
    }
}
extension AssistantTask { var numbered: String? { number.map { "#\($0)" } } }

struct TaskLook {
    let ink, fill: Token
    init(_ state: AssistantTask.State, works: Bool = false) {
        (ink, fill) = switch state {
        case .needsInput: (.you, .youTint); case .readyForReview: (.on, .onTint)
        case .inProgress: works ? (.asst, .asstTint) : (.ink2, .raised); case .upNext, .resolved: (.ink3, .raised)
        }
    }
}

struct ElapsedClock: View {
    let since: Date
    var body: some View { TimelineView(.periodic(from: since, by: 1)) { Text(TurnLine.said($0.date.timeIntervalSince(since))).monospacedDigit().fixedSize() } }
}

struct WorkingMark: View {
    var since: Date?; var words = AssistantWords.atWork.said
    var body: some View {
        HStack(spacing: 6) {
            WritingDots(writes: true, dot: 2.2, pitch: 3.4, lift: 2).frame(width: 9, height: 8)
            Text(words).font(.tilo(12, .medium, relativeTo: .caption)).foregroundStyle(Token.asst).lineLimit(1)
            if let since { ElapsedClock(since: since).font(.small12).foregroundStyle(Token.ink2) }
        }.accessibilityElement(children: .combine)
    }
}

struct TaskStatusBox: View {
    let state: AssistantTask.State; var works = false
    @ScaledMetric(relativeTo: .body) private var grown: CGFloat = 1
    var body: some View {
        let side = 26 * min(max(grown, 1), 2), look = TaskLook(state, works: works)
        Group {
            switch state {
            case .inProgress where works: WritingDots(writes: true, dot: 2.8, pitch: 4.4, lift: 2.6)
            case .inProgress: Glyph(.run); case .needsInput: Glyph(.ask); case .readyForReview, .resolved: Glyph(.check)
            case .upNext: Circle().strokeBorder(style: StrokeStyle(lineWidth: 1.5)).frame(width: 11, height: 11)
            }
        }
        .foregroundStyle(look.ink).frame(width: side, height: side)
        .background(look.fill, in: RoundedRectangle(cornerRadius: 8, style: .continuous)).accessibilityHidden(true)
    }
}

struct TaskStatusChip: View {
    let state: AssistantTask.State; var since: Date?
    var body: some View {
        let works = state == .inProgress && since != nil, look = TaskLook(state, works: works)
        HStack(spacing: 6) {
            if works { WorkingMark(since: since) }
            else {
                switch state {
                case .needsInput: Circle().fill(Token.you).frame(width: 6, height: 6)
                case .readyForReview, .resolved: Glyph(.check, side: 12, grows: false)
                case .inProgress, .upNext: EmptyView()
                }
                Text(state.named.said).font(.tilo(12, .medium, relativeTo: .caption)).lineLimit(1)
            }
        }
        .foregroundStyle(state == .needsInput ? Token.you : look.ink == .ink3 ? Token.ink2 : look.ink)
        .padding(.horizontal, 9).padding(.vertical, 4).background(look.fill, in: Capsule())
        .fixedSize(horizontal: true, vertical: false).accessibilityElement(children: .combine)
    }
}

struct LivePill: View {
    enum Tone { case working, needsYou }
    let words: String; var tone = Tone.working; var moves = false; var since: Date?; var note: String?; var roomy = false
    var body: some View {
        HStack(spacing: 6) {
            if moves, tone == .working { WritingDots(writes: true, dot: 2.2, pitch: 3.4, lift: 2).frame(width: 9, height: 8) }
            else { Circle().fill(tone == .needsYou ? Token.you : Token.asst).frame(width: 6, height: 6) }
            Text(words).font(.tilo(12, .medium, relativeTo: .caption)).foregroundStyle(Token.ink).lineLimit(1)
            if let note { Text(note).font(.tilo(11.5, .semibold, relativeTo: .caption)).foregroundStyle(Token.you).lineLimit(1) }
            if let since { ElapsedClock(since: since).font(.small12).foregroundStyle(Token.ink2) }
        }
        .padding(.horizontal, roomy ? 11 : 10).padding(.vertical, roomy ? 8 : 5)
        .background(tone == .needsYou ? Token.youTint : Token.asstTint, in: Capsule()).contentShape(Capsule())
    }
}

struct PillPress: ButtonStyle { func makeBody(configuration: Configuration) -> some View { configuration.label.opacity(configuration.isPressed ? 0.7 : 1) } }

struct RowLift: ButtonStyle {
    var bleed: CGFloat = 8; var lift = Token.raised
    func makeBody(configuration: Configuration) -> some View { RowLiftBody(configuration: configuration, bleed: bleed, lift: lift) }
}
private struct RowLiftBody: View {
    let configuration: ButtonStyle.Configuration; let bleed: CGFloat; let lift: Token
    @Environment(\.accessibilityReduceMotion) private var reduced; @State private var hovered = false
    var body: some View {
        configuration.label.frame(maxWidth: .infinity, alignment: .leading)
            .background { RoundedRectangle(cornerRadius: Measure.rowRadius, style: .continuous).fill(hovered || configuration.isPressed ? lift : Token.clear).padding(.horizontal, -bleed) }
            .opacity(configuration.isPressed ? 0.72 : 1).contentShape(Rectangle())
            #if os(macOS)
            .onHover { over in if reduced || over { hovered = over } else { withAnimation(.easeOut(duration: Motion.fast)) { hovered = over } } }
            #endif
    }
}

struct Chevron: View { var side: CGFloat = 11; var body: some View { Glyph(.back, side: side, grows: false).rotationEffect(.degrees(180)).foregroundStyle(Token.ink3) } }

struct WaitingLines: View {
    var count = 3
    var body: some View {
        VStack(alignment: .leading, spacing: 9) {
            ForEach(0..<count, id: \.self) { i in
                RoundedRectangle(cornerRadius: 4, style: .continuous).fill(Token.raised).frame(height: 10).frame(maxWidth: i == count - 1 ? 180 : .infinity, alignment: .leading)
            }
        }.accessibilityHidden(true)
    }
}

struct Drawn: View {
    enum Kind { case reply, quote, copy, mail, nodes, phone, folder, key, moon, target, calendar, globe, shield, person, laptop, lock, tick }
    let kind: Kind; var side: CGFloat = 16; var grows = true
    @ScaledMetric(relativeTo: .body) private var grown: CGFloat = 1
    init(_ kind: Kind, side: CGFloat = 16, grows: Bool = true) { self.kind = kind; self.side = side; self.grows = grows }
    var body: some View {
        let side = side * (grows ? min(max(grown, 1), 2) : 1), scale = side / 16
        kind.path.applying(CGAffineTransform(scaleX: scale, y: scale))
            .stroke(style: StrokeStyle(lineWidth: 1.5 * scale, lineCap: .round, lineJoin: .round))
            .frame(width: side, height: side).accessibilityHidden(true)
    }
}

extension Drawn.Kind {
    private var parts: [Sign.Part] {
        switch self {
        case .reply: [.path("M6.5 4.5L3 8l3.5 3.5M3 8h6.5a3.5 3.5 0 0 1 3.5 3.5V12")]
        case .quote: [.path("M6.5 5Q3 5 3 8.5v3h3.2V8.5H3"), .path("M12.8 5Q9.3 5 9.3 8.5v3h3.2V8.5H9.3")]
        case .copy: [.rect(CGRect(x: 5.5, y: 5.5, width: 8, height: 8), 1.75), .path("M3.5 10.5H3a1 1 0 0 1-1-1V3a1 1 0 0 1 1-1h6.5a1 1 0 0 1 1 1v.5")]
        case .mail: [.rect(CGRect(x: 2.5, y: 4, width: 11, height: 8), 1.5), .path("M3 5.2l5 3.8 5-3.8")]
        case .nodes: [.circle(CGPoint(x: 4.5, y: 8), 2), .circle(CGPoint(x: 11.5, y: 8), 2), .path("M6.5 8h3")]
        case .phone: [.rect(CGRect(x: 4.5, y: 2, width: 7, height: 12), 1.75), .path("M7.25 11.5h1.5")]
        case .folder: [.path("M2.5 5.2a1.2 1.2 0 0 1 1.2-1.2h2.6l1.3 1.5h4.7a1.2 1.2 0 0 1 1.2 1.2v4.6a1.2 1.2 0 0 1-1.2 1.2H3.7a1.2 1.2 0 0 1-1.2-1.2z")]
        case .key: [.circle(CGPoint(x: 5.2, y: 10.8), 2.4), .path("M7 9l5.5-5.5M10.3 5.7l1.6 1.6M8.6 7.4l1.2 1.2")]
        case .moon: [.path("M13 9.2A5.2 5.2 0 1 1 6.8 3a4.2 4.2 0 0 0 6.2 6.2z")]
        case .target: [.circle(CGPoint(x: 8, y: 8), 5.5), .circle(CGPoint(x: 8, y: 8), 2)]
        case .calendar: [.rect(CGRect(x: 2.5, y: 3.5, width: 11, height: 10), 1.75), .path("M2.5 6.8h11M5.6 2.2v2.4M10.4 2.2v2.4")]
        case .globe: [.circle(CGPoint(x: 8, y: 8), 5.5), .path("M2.5 8h11M8 2.5Q5.2 8 8 13.5M8 2.5Q10.8 8 8 13.5")]
        case .shield: [.path("M8 2.2l4.6 1.6v3.6c0 2.9-1.9 5-4.6 6.2C5.3 12.4 3.4 10.3 3.4 7.4V3.8z")]
        case .person: [.circle(CGPoint(x: 8, y: 5.8), 2.6), .path("M3.2 13.2a4.8 4.8 0 0 1 9.6 0")]
        case .laptop: [.rect(CGRect(x: 3.5, y: 3.5, width: 9, height: 6.5), 1.2), .path("M2 12.5h12")]
        case .lock: [.rect(CGRect(x: 4, y: 7.5, width: 8, height: 6), 1.5), .path("M5.8 7.5V5.6a2.2 2.2 0 0 1 4.4 0v1.9")]
        case .tick: [.path("M4.6 8.4l2.3 2.3 4.5-5")]
        }
    }
    var path: Path {
        var path = Path()
        for part in parts {
            switch part {
            case .path(let w): path.addPath(SVGPath.path(w))
            case .rect(let r, let c): path.addRoundedRect(in: r, cornerSize: CGSize(width: c, height: c))
            case .circle(let c, let r): path.addEllipse(in: CGRect(x: c.x - r, y: c.y - r, width: r * 2, height: r * 2))
            }
        }
        return path
    }
}

extension Token { static let lifted = Token(light: Token.content.light, dark: Token.line.dark) }

struct CountBadge: View {
    let count: Int
    var body: some View {
        Text(String(count)).font(.tilo(10.5, .semibold, relativeTo: .caption2)).monospacedDigit().foregroundStyle(Token.onColour)
            .padding(.horizontal, 4.5).frame(minWidth: 16, minHeight: 16).background(Token.you, in: Capsule()).fixedSize().accessibilityHidden(true)
    }
}

struct WorkingTasksPill: View {
    var roomy = false
    @Environment(AssistantModel.self) private var model; @Environment(OpenedTask.self) private var opened: OpenedTask?
    var body: some View {
        let working = model.tasks.filter(\.isActivelyWorking)
        if let first = working.first {
            let alone = working.count == 1
            let words = alone ? first.title : AssistantWords.tasksWorkingCount.said(["count": String(working.count)])
            let hint = alone ? AssistantWords.opensTask.said : AssistantWords.showTasks.said
            Button {
                if alone, let opened { opened.open(first.id) }
                else { if model.chat == nil { model.open(.main) }; model.putAwayStage(); model.showTasks(.active) }
            } label: { HugOrFill(most: 280) { LivePill(words: words, moves: true, since: alone ? first.workingSince : nil, roomy: roomy) } }
            .buttonStyle(PillPress()).accessibilityLabel("\(words), \(AssistantWords.atWork.said)").accessibilityHint(hint).tip(hint)
        }
    }
}

struct StatePill: View {
    enum Tone { case on, you, asst, quiet }
    let words: String; var tone = Tone.quiet; var isLive = false
    var body: some View {
        let (ink, fill): (Token, Token) = switch tone { case .on: (.on, .onTint); case .you: (.you, .youTint); case .asst: (.asst, .asstTint); case .quiet: (.ink2, .raised) }
        HStack(spacing: 4) {
            if isLive { Circle().frame(width: 6, height: 6) } else if tone == .on { Glyph(.check, side: 11, grows: false) }
            Text(words).font(.tag115).lineLimit(1)
        }
        .foregroundStyle(ink).padding(.horizontal, 8).padding(.vertical, 3).background(fill, in: Capsule()).fixedSize().accessibilityElement(children: .combine)
    }
}

struct KeyHint: View {
    let keys: [String]; let does: String
    var body: some View {
        HStack(spacing: 4) {
            ForEach(keys, id: \.self) {
                Text($0).font(.tilo(10.5, .medium, relativeTo: .caption2)).foregroundStyle(Token.ink2)
                    .padding(.horizontal, 5).padding(.vertical, 1).bordered(Token.raised, radius: 4)
            }
            Text(does).font(.small12).foregroundStyle(Token.ink3)
        }.fixedSize()
    }
}

struct Hairline: View { var body: some View { Rectangle().fill(Token.line).frame(height: 1) } }

struct SheetCloseButton: View {
    var framed = false; let action: () -> Void
    var body: some View {
        Button(action: action) {
            if framed { Glyph(.x).frame(width: 28, height: 28).contentShape(Rectangle()) }
            else { Glyph(.x).contentShape(Rectangle().inset(by: -6)) }
        }.buttonStyle(.plain).foregroundStyle(Token.ink3).keyboardShortcut(.cancelAction).accessibilityLabel(AssistantWords.close.said)
    }
}

struct SheetTitleBar: View {
    let title: String; let close: () -> Void
    var body: some View {
        HStack { Text(title).font(.title15).foregroundStyle(Token.ink).accessibilityAddTraits(.isHeader); Spacer(minLength: 0); SheetCloseButton(action: close) }
    }
}

extension View {
    func capsuleGround(_ ground: Token, edge: Token) -> some View { background { Capsule().fill(edge); Capsule().fill(ground).padding(1) } }
    func bottomHairline(_ shown: Bool = true) -> some View { overlay(alignment: .bottom) { if shown { Hairline() } } }
    func bordered<S: ShapeStyle>(_ fill: Token, edge: S, radius: CGFloat, lineWidth: CGFloat = 1) -> some View {
        let s = RoundedRectangle(cornerRadius: radius, style: .continuous)
        return background(fill, in: s).overlay { s.strokeBorder(edge, lineWidth: lineWidth) }
    }
    func bordered(_ fill: Token, radius: CGFloat, lineWidth: CGFloat = 1) -> some View { bordered(fill, edge: Token.line, radius: radius, lineWidth: lineWidth) }
}
