import AssistantCore
import SwiftUI

// The small things a conversation is made of, each as the drawing draws it.

extension String {
    /// A line as it is read out: the drawing's dots between facts are pauses, not words.
    var spoken: String {
        replacingOccurrences(of: " · ", with: ", ").replacingOccurrences(of: "· ", with: "")
    }
}

/// Children one after the other, on as many lines as it takes: the drawing's wrapping rows. A
/// child wider than a whole line gets the line and wraps inside it.
struct Flow: Layout {
    var spacing: CGFloat = 8
    var lineSpacing: CGFloat = 8

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let lines = lines(of: subviews, within: proposal.width ?? .infinity)
        let width = lines.map(\.width).max() ?? 0
        let height = lines.map(\.height).reduce(0, +) + lineSpacing * CGFloat(max(0, lines.count - 1))
        return CGSize(width: width, height: height)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        var y = bounds.minY
        for line in lines(of: subviews, within: bounds.width) {
            var x = bounds.minX
            for member in line.members {
                // Placed at the size it was measured at: what was given a line to wrap in wraps in it.
                subviews[member.index].place(at: CGPoint(x: x, y: y + (line.height - member.size.height) / 2), anchor: .topLeading,
                                             proposal: ProposedViewSize(member.size))
                x += member.size.width + spacing
            }
            y += line.height + lineSpacing
        }
    }

    private struct Line {
        var members: [(index: Int, size: CGSize)] = []
        var width: CGFloat = 0
        var height: CGFloat = 0
    }

    private func lines(of subviews: Subviews, within width: CGFloat) -> [Line] {
        var lines: [Line] = []
        var line = Line()
        for index in subviews.indices {
            let ideal = subviews[index].sizeThatFits(.unspecified)
            var size = ideal.width > width ? subviews[index].sizeThatFits(ProposedViewSize(width: width, height: nil)) : ideal
            size.width = min(size.width, width)
            if !line.members.isEmpty, line.width + spacing + size.width > width {
                lines.append(line)
                line = Line()
            }
            line.width += (line.members.isEmpty ? 0 : spacing) + size.width
            line.height = max(line.height, size.height)
            line.members.append((index, size))
        }
        if !line.members.isEmpty { lines.append(line) }
        return lines
    }
}

extension View {
    /// A tip for the pointer, on a Mac. A phone has no pointer, and would read the tip out after the name.
    @ViewBuilder
    func tip(_ words: String) -> some View {
        #if os(macOS)
        help(words)
        #else
        self
        #endif
    }
}

/// As wide as what it holds while that fits on one line, and as wide as it may be once it does
/// not: how a page sizes a box around words, and so how the drawing's bubbles are sized.
struct HugOrFill: Layout {
    let most: CGFloat

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        guard let held = subviews.first else { return .zero }
        let room = min(most, proposal.width ?? most)
        let own = held.sizeThatFits(.unspecified)
        guard own.width > room else { return own }
        return CGSize(width: room, height: held.sizeThatFits(ProposedViewSize(width: room, height: nil)).height)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        subviews.first?.place(at: bounds.origin, anchor: .topLeading, proposal: ProposedViewSize(bounds.size))
    }
}

/// Whose bubble: the assistant's, the person's, the main agent's.
enum BubbleTone {
    case plain, me, lead
}

/// A bubble: `.b`, `.b.me`, `.b.lead`.
struct Bubble<Content: View>: View {
    var tone = BubbleTone.plain
    /// Whether its menu answers it where it stands, or leads to the chat to answer it in.
    var answersInPlace = true
    /// The piece's words, where a person may copy them or mark a part of them: the bubble then
    /// has the piece's menu.
    var words: PieceWords?
    /// Whether, on a Mac, a drag marks the words where they stand: a message's do.
    var marks = false
    @ViewBuilder var content: Content

    #if os(macOS)
    @State private var hovered = false
    @Environment(\.rosterHoveredPiece) private var picturedPiece

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: 16, style: .circular)
        HugOrFill(most: 548) {
            content.font(.system(size: 13.5))
                .lineHeight(.exact(points: 19))
                .foregroundStyle(tone == .me ? RosterColor.meInk : RosterColor.ink)
                .padding(.horizontal, 12).padding(.top, 6).padding(.bottom, 7)
        }
        .background {
            switch tone {
            case .plain:
                shape.fill(hovered || (picturedPiece != nil && picturedPiece == words?.id) ? RosterColor.bubbleHover : RosterColor.bubble)
            case .me: shape.fill(RosterColor.me)
            case .lead: shape.strokeBorder(RosterColor.border, lineWidth: 1)
            }
        }
        .onHover { hovered = $0 }
        .modifier(RosterJobLandmark())
        .modifier(PieceMenu(words: words, marks: marks, answersInPlace: answersInPlace))
        .environment(\.rosterBubbleTone, tone)
        .frame(maxWidth: .infinity, alignment: tone == .plain ? .leading : .trailing)
    }
    #else
    var body: some View {
        HugOrFill(most: Measure.bubbleWidth) {
            content
                .font(.body14)
                .foregroundStyle(Token.ink)
                .padding(.horizontal, 14)
                .padding(.vertical, 9)
        }
        // The drawing's own roundness, a little more than a card's: a bubble is the roundest thing
        // in a conversation, so that what is said stands as one thing and nothing is cut close.
        .background {
            RoundedRectangle(cornerRadius: Measure.bubbleRadius, style: .continuous).fill(fill)
        }
        // Its menu, and on a Mac the bar of the three things a person does with a piece where the pointer rests.
        .modifier(PieceMenu(words: words, marks: marks, answersInPlace: answersInPlace))
        .frame(maxWidth: .infinity, alignment: tone == .me ? .trailing : .leading)
    }

    #endif

    private var fill: Token {
        switch tone {
        case .plain: .raised
        case .me: .youTint
        case .lead: .asstTint
        }
    }
}

/// A message's Markdown as a bubble shows it: paragraphs, lists, headings, code.
struct MarkdownText: View {
    let text: String
    /// Whether the message is still being written: then its end is read as it will stand.
    var isWritten = false

    var body: some View {
        let blocks = Markdown.blocks(in: text, whileWritten: isWritten)
        VStack(alignment: .leading, spacing: blockGap) {
            ForEach(Array(blocks.enumerated()), id: \.offset) { index, block in
                switch block {
                case .paragraph(let words):
                    paragraph(words)
                case .heading(let level, let words):
                    inline(words).font(.tilo(level == 1 ? 17 : 15, .semibold))
                case .bullets(let entries):
                    list(entries.map { ("•", $0) }, width: bulletWidth)
                        .padding(.top, index > 0 ? listLead : 0)
                case .numbered(let first, let entries):
                    list(entries.enumerated().map { ("\(first + $0.offset).", $0.element) }, width: 22)
                case .code(let code):
                    Text(code).font(.tiloMono(12.5)).padding(8)
                        .background(Token.content, in: RoundedRectangle(cornerRadius: 6))
                case .quote(let words):
                    inline(words).foregroundStyle(Token.ink2).padding(.leading, 10)
                        .overlay(alignment: .leading) { Rectangle().fill(Token.ink3).frame(width: 2) }
                }
            }
        }
        .fixedSize(horizontal: false, vertical: true)
    }

    private func list(_ entries: [(String, String)], width: CGFloat) -> some View {
        VStack(alignment: .leading, spacing: blockGap == 0 ? 0 : 2) {
            ForEach(Array(entries.enumerated()), id: \.offset) { _, entry in
                HStack(alignment: .firstTextBaseline, spacing: 0) {
                    if entry.0 == "•" {
                        // The drawing's round sign, at the height of the small letters' middle.
                        Circle().fill(bulletColor).frame(width: bulletSize, height: bulletSize)
                            .alignmentGuide(.firstTextBaseline) { $0[.bottom] + 0.9 }
                            .padding(.leading, 3)
                            .frame(width: width, alignment: .leading)
                            .accessibilityHidden(true)
                    } else {
                        // Figures of one width, as a page sets a list's numbers.
                        Text(entry.0).monospacedDigit().frame(width: width, alignment: .leading)
                    }
                    inline(entry.1)
                }
            }
        }
    }

    #if os(macOS)
    private let blockGap: CGFloat = 0, bulletWidth: CGFloat = 14, bulletSize: CGFloat = 4, listLead: CGFloat = 1
    private var bulletColor: Color { RosterColor.ink3 }
    @ViewBuilder private func paragraph(_ words: String) -> some View {
        RosterParagraph(words: words)
    }
    #else
    private let blockGap: CGFloat = 6, bulletWidth: CGFloat = 15.4, bulletSize: CGFloat = 5, listLead: CGFloat = 0
    private var bulletColor: Token { .ink }
    private func paragraph(_ words: String) -> Text { inline(words) }
    #endif

    private func inline(_ words: String) -> Text {
        guard let read = InlineReadings.reading(of: words) else { return Text(words) }
        return Text(read)
    }
}

/// A day and time between pieces: `.time`.
struct TimeMark: View {
    let words: String

    var body: some View {
        Text(words).font(.small12).foregroundStyle(Token.ink3)
            .padding(.top, 10).padding(.bottom, 2).frame(maxWidth: .infinity)
            .accessibilityAddTraits(.isHeader)
    }
}

/// The Important mark: `.imp`.
struct ImportantMark: View {
    var body: some View {
        HStack(spacing: 5) {
            Circle().fill(Token.you).frame(width: 7, height: 7)
            Text(AssistantWords.important.said).font(.tilo(12, .semibold, relativeTo: .caption)).foregroundStyle(Token.you)
        }
        .accessibilityElement(children: .combine)
    }
}

/// The small green sign of something the assistant watches: `.eye`.
struct EyeChip: View {
    /// How much larger the person's text is than the drawing's: the sign grows with it, up to twice.
    @ScaledMetric(relativeTo: .body) private var grown: CGFloat = 1

    var body: some View {
        let side = 20 * min(max(grown, 1), 2)
        Glyph(.eye, side: 13).foregroundStyle(Token.on)
            .frame(width: side, height: side)
            .background(Token.onTint, in: RoundedRectangle(cornerRadius: 6))
    }
}

/// The line that names a task above its pieces: `.task`. Where the window is too narrow for
/// all of it, what does not fit goes under the title, where the title's words begin.
struct TaskLineView: View {
    let line: TaskLine
    let isImportant: Bool
    /// The piece the line stands before and the conversation it stands in: its replies open under it.
    let before: Item.ID
    let chat: Chat
    @Environment(AssistantModel.self) private var model
    @Environment(\.wording) private var wording

    var body: some View {
        let said = wording.line(line.state)
        let replies = line.state.replies
        HStack(alignment: .top, spacing: 7) {
            Glyph(.into).foregroundStyle(Token.ink3).frame(minHeight: 20)
            EyeChip()
            TitleRun(spacing: 7, lineSpacing: 2) {
                Text(line.title).foregroundStyle(Token.ink)
                    .layoutValue(key: TitleRun.Part.self, value: .title)
                    .accessibilityLabel(spoken(nil))
                    .accessibilityAddTraits(.isHeader)
                if let said {
                    if let replies {
                        // The replies open under the line, and the same words put them away again.
                        Button("· \(said)") { model.toggleReplies(of: line.task, under: before, in: chat) }
                            .buttonStyle(.plain).foregroundStyle(Token.asst)
                            .accessibilityLabel(model.repliesStandOpen(before) ? AssistantWords.hideReplies.said
                                : AssistantWords.counted(replies, one: .showReplyOne, many: .showReplyMany))
                    } else {
                        Text("· \(said)").foregroundStyle(Token.ink3)
                    }
                }
                if isImportant {
                    ImportantMark().layoutValue(key: TitleRun.Part.self, value: .mark)
                        .accessibilityHidden(replies != nil)
                }
            }
            .frame(minHeight: 20)
        }
        .font(.line135)
        .padding(.top, 6)
        // One heading that says all of it; where the replies can be opened, the heading and that button.
        .accessibilityElement(children: replies == nil ? .ignore : .contain)
        .accessibilityLabel(spoken(said))
        .accessibilityAddTraits(replies == nil ? .isHeader : [])
    }

    /// The line as it is read out: the task, how it stands, and that it is important.
    private func spoken(_ said: String?) -> String {
        [line.title, said, isImportant ? AssistantWords.important.said : nil].compactMap { $0 }.joined(separator: ", ")
    }
}

private extension TaskLine.State {
    var replies: Int? {
        if case .replies(let count) = self { count } else { nil }
    }
}

/// A task's title with what follows it. While all of it fits on one line it stands as the
/// drawing has it: the title, how the task stands, the Important mark. Where it does not, the
/// mark stays on the title's line while it fits there, and the rest goes under the title.
struct TitleRun: Layout {
    enum Role: Sendable {
        case title, rest, mark
    }

    struct Part: LayoutValueKey {
        static let defaultValue = Role.rest
    }

    var spacing: CGFloat = 7
    var lineSpacing: CGFloat = 2

    private struct Placed {
        var index: Int
        var size: CGSize
    }

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let rows = rows(of: subviews, within: proposal.width ?? .infinity)
        let width = rows.map { width(of: $0) }.max() ?? 0
        let height = rows.map { height(of: $0) }.reduce(0, +) + lineSpacing * CGFloat(max(0, rows.count - 1))
        return CGSize(width: width, height: height)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        var y = bounds.minY
        for row in rows(of: subviews, within: bounds.width) {
            let tall = height(of: row)
            var x = bounds.minX
            for placed in row {
                subviews[placed.index].place(at: CGPoint(x: x, y: y + (tall - placed.size.height) / 2), anchor: .topLeading,
                                             proposal: ProposedViewSize(placed.size))
                x += placed.size.width + spacing
            }
            y += tall + lineSpacing
        }
    }

    private func width(of row: [Placed]) -> CGFloat {
        row.map(\.size.width).reduce(0, +) + spacing * CGFloat(max(0, row.count - 1))
    }

    private func height(of row: [Placed]) -> CGFloat {
        row.map(\.size.height).max() ?? 0
    }

    private func rows(of subviews: Subviews, within width: CGFloat) -> [[Placed]] {
        func fitted(_ index: Int) -> CGSize {
            let ideal = subviews[index].sizeThatFits(.unspecified)
            guard ideal.width > width else { return ideal }
            return subviews[index].sizeThatFits(ProposedViewSize(width: max(width, 0), height: nil))
        }
        let ideal = subviews.indices.map { subviews[$0].sizeThatFits(.unspecified) }
        let whole = ideal.map(\.width).reduce(0, +) + spacing * CGFloat(max(0, subviews.count - 1))
        if whole <= width { return [subviews.indices.map { Placed(index: $0, size: ideal[$0]) }] }

        var rows: [[Placed]] = []
        var later = Array(subviews.indices)
        // The title's line, with the mark beside it while both fit.
        if let title = subviews.indices.first(where: { subviews[$0][Part.self] == .title }) {
            let mark = subviews.indices.first { subviews[$0][Part.self] == .mark }
            let beside = mark.map { ideal[title].width + spacing + ideal[$0].width <= width } ?? false
            var first = [Placed(index: title, size: fitted(title))]
            if let mark, beside { first.append(Placed(index: mark, size: ideal[mark])) }
            rows.append(first)
            later.removeAll { $0 == title || (beside && $0 == mark) }
        }
        // What is left, one after the other, on as many lines as it takes.
        var row: [Placed] = []
        var used: CGFloat = 0
        for index in later {
            let size = fitted(index)
            if !row.isEmpty, used + spacing + size.width > width {
                rows.append(row)
                row = []
                used = 0
            }
            used += (row.isEmpty ? 0 : spacing) + size.width
            row.append(Placed(index: index, size: size))
        }
        if !row.isEmpty { rows.append(row) }
        return rows
    }
}

/// A quick answer: `.q`, and `.q.go` for the one the assistant expects first.
struct PillStyle: ButtonStyle {
    var isMain = false
    @Environment(\.isEnabled) private var isEnabled

    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .font(.tilo(13.5, isMain ? .medium : .regular, relativeTo: .callout))
            .foregroundStyle(isMain ? Token.content : Token.ink)
            .padding(.horizontal, 12)
            .padding(.vertical, 5)
            .background {
                // The drawing's one-point line, as a shape with the ground a point inside it. Round as
                // a pill while the answer is one line; an answer that takes more keeps its words inside.
                RoundedRectangle(cornerRadius: 17).fill(isMain ? Token.ink : Token.line)
                if !isMain { RoundedRectangle(cornerRadius: 16).fill(Token.content).padding(1) }
            }
            .opacity(configuration.isPressed ? 0.7 : (isEnabled ? 1 : 0.45))
            .contentShape(RoundedRectangle(cornerRadius: 17))
    }
}

struct BoxButtonStyle: ButtonStyle {
    var isMain = false
    func makeBody(configuration: Configuration) -> some View { BoxButtonBody(configuration: configuration, isMain: isMain) }
}

private struct BoxButtonBody: View {
    let configuration: ButtonStyle.Configuration
    let isMain: Bool
    @Environment(\.isEnabled) private var isEnabled
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.accessibilityReduceMotion) private var reduced
    @State private var hovered = false

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: 8, style: .continuous)
        let secondaryFill: Token = colorScheme == .dark ? (hovered ? .line : .raised) : (hovered ? .raised : .content)
        configuration.label
            .font(.button13).foregroundStyle(isMain ? Token.content : Token.ink)
            .padding(.horizontal, 12).padding(.vertical, 6)
            .background(isMain ? Token.ink : secondaryFill, in: shape)
            .overlay { if !isMain { shape.strokeBorder(Token.ink3.opacity(hovered ? 0.55 : 0.36), lineWidth: 1) } }
            .shadow(color: (!isMain && !configuration.isPressed && colorScheme == .light) ? Token.shadowNear.color(colorScheme) : .clear, radius: 1.5, y: 1)
            .opacity(configuration.isPressed ? 0.72 : (isEnabled ? 1 : 0.45))
            .contentShape(shape)
            #if os(macOS)
            .onHover { isHovered in
                if reduced { hovered = isHovered } else { withAnimation(.easeOut(duration: Motion.fast)) { hovered = isHovered } }
            }
            #endif
    }
}

/// A word that leads somewhere, in the assistant's colour: `.lnk`, `.a`.
struct LinkStyle: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View {
        configuration.label.foregroundStyle(Token.asst).opacity(configuration.isPressed ? 0.6 : 1)
            .contentShape(Rectangle())
    }
}

/// The answers under a question: `.qa`.
struct QuickAnswers: View {
    let choices: [Choice]
    let chosen: Choice.ID?
    let answer: (Choice) -> Void

    var body: some View {
        if let chosen, let choice = choices.first(where: { $0.id == chosen }) {
            Text(AssistantWords.youChose.said(["answer": choice.title])).font(.small12).foregroundStyle(Token.ink3)
                .frame(maxWidth: .infinity).padding(.vertical, 2)
        } else {
            Flow(spacing: 8, lineSpacing: 8) {
                ForEach(choices) { choice in
                    Button(choice.title) { answer(choice) }.buttonStyle(PillStyle(isMain: choice.isMain))
                }
            }
            .padding(.top, 2)
            // Read out as what it is: a question that waits, then its answers.
            .accessibilityElement(children: .contain)
            .accessibilityLabel(AssistantWords.waitsForAnswer.said)
        }
    }
}

struct ReviewLine: View {
    let ready: Int
    @Environment(AssistantModel.self) private var model
    @Environment(OpenedTask.self) private var opened: OpenedTask?
    @Environment(\.dynamicTypeSize) private var textSize

    var body: some View {
        let first = model.tasks(.readyForReview).first
        let large = textSize.isAccessibilitySize
        let row = large ? AnyLayout(VStackLayout(alignment: .leading, spacing: 8)) : AnyLayout(HStackLayout(spacing: 12))
        let shape = RoundedRectangle(cornerRadius: Measure.bubbleRadius, style: .continuous)
        row {
            HStack(spacing: 8) {
                Glyph(.check).foregroundStyle(Token.on)
                Text(AssistantWords.counted(ready, one: .readyOne, many: .readyMany)).font(.tilo(14, .semibold)).foregroundStyle(Token.ink)
            }
            if !large { Spacer(minLength: 0) }
            HStack(spacing: 14) {
                Button(AssistantWords.seeAllTasks.said) { model.showTasks(.active) }.buttonStyle(LinkStyle()).font(.small125)
                if let opened, let first {
                    Button(AssistantWords.review.said) { opened.review(first.id) }
                        .buttonStyle(BoxButtonStyle(isMain: true)).accessibilityHint(AssistantWords.opensTask.said)
                }
            }
        }
        .padding(.leading, 16).padding(.trailing, 12).padding(.vertical, 10)
        .background(Token.raised, in: shape)
        .overlay(alignment: .leading) { Rectangle().fill(Token.on).frame(width: 3).accessibilityHidden(true) }
        .clipShape(shape)
        .frame(maxWidth: Measure.bubbleWidth, alignment: .leading).frame(maxWidth: .infinity, alignment: .leading)
    }
}

struct Fine: View {
    let words: String
    var body: some View { Text(words).font(.small12).foregroundStyle(Token.ink3).fixedSize(horizontal: false, vertical: true) }
}

struct LiveThingPlace: View {
    let thing: LiveThing
    var allowsInline = true
    @Environment(\.liveThingView) private var draw
    @Environment(AssistantModel.self) private var model: AssistantModel?

    private var isStaged: Bool { model?.isStaged(thing) ?? false }
    private var isNewestOfItsThing: Bool {
        guard let model else { return true }
        return (model.liveThings(in: thing.chat).first { $0.mountKey == thing.mountKey }?.id ?? thing.id) == thing.id
    }
    private var showsInline: Bool { !isStaged && allowsInline && isNewestOfItsThing }
    #if os(macOS)
    static let maxInlineViewHeight: CGFloat = 360
    #else
    static let maxInlineViewHeight: CGFloat = 320
    #endif

    var body: some View {
        let shown = model?.withLiveTitle(thing) ?? thing
        let shape = RoundedRectangle(cornerRadius: Measure.cardRadius, style: .continuous)
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 8) {
                if isStaged { Circle().fill(Token.asst).frame(width: 7, height: 7) }
                Text(shown.called).font(.small12).foregroundStyle(isStaged ? Token.ink : Token.ink2).lineLimit(1)
                Spacer(minLength: 8)
                if let model {
                    #if os(macOS)
                    Button("\(AssistantWords.openInStage.said) ⤢") { model.show(shown) }.buttonStyle(BoxButtonStyle())
                    #else
                    Button("\(AssistantWords.openFullScreen.said) ⤢") { model.show(shown) }.buttonStyle(BoxButtonStyle())
                    #endif
                }
            }
            .padding(.horizontal, 12).padding(.vertical, showsInline ? 7 : 10).accessibilityElement(children: .combine)
            if showsInline {
                Hairline()
                Group {
                    if let draw {
                        draw(shown).buttonStyle(BoxButtonStyle())
                    } else {
                        VStack(spacing: 6) {
                            Mark(side: 22)
                            Text(shown.called).font(.tilo(14, .medium)).foregroundStyle(Token.ink)
                            Fine(words: AssistantWords.liveThing.said)
                        }
                        .frame(maxWidth: .infinity).frame(height: Self.maxInlineViewHeight)
                    }
                }
                .frame(maxWidth: .infinity).frame(maxHeight: shown.sizesItself ? Self.maxInlineViewHeight : nil, alignment: .top)
                .clipped().accessibilityLabel(shown.called)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading).background(Token.raised).clipShape(shape)
        .overlay { shape.strokeBorder(Token.line, lineWidth: 1) }
    }
}
