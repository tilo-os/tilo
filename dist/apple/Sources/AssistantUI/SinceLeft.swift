import AssistantCore
import SwiftUI

struct SinceLeftCard: View {
    let since: SinceLeft
    @Environment(AssistantModel.self) private var model
    @Environment(\.wording) private var wording
    @Environment(\.accessibilityReduceMotion) private var reduced

    static let most = 3
    var emphasis: CardEmphasis { since.waiting.isEmpty ? .quiet : .waiting }
    var orderedWaits: [SinceLeft.Line] { since.waiting + since.waits.filter { $0.state != .waiting } }

    var body: some View {
        CardBox(name: AssistantWords.sinceLeft.said, note: wording.mark(since.left), emphasis: emphasis) {
            VStack(alignment: .leading, spacing: 12) {
                waitingSection(since.waits)
                quietSection(AssistantWords.sinceDidAlone.said, since.didAlone, handledQuietly: true)
                quietSection(AssistantWords.sinceCameIn.said, since.cameIn, handledQuietly: false)
            }
        }
        .animation(reduced ? nil : .easeOut(duration: Motion.fast), value: since.waits)
        .accessibilityElement(children: .contain)
        .accessibilityLabel(AssistantWords.sinceLeft.said)
    }

    @ViewBuilder private func waitingSection(_ all: [SinceLeft.Line]) -> some View {
        if !all.isEmpty {
            let waiting = since.waiting
            let ordered = orderedWaits
            VStack(alignment: .leading, spacing: 7) {
                HStack(spacing: 8) {
                    HStack(spacing: 6) {
                        Circle().fill(waiting.isEmpty ? Token.ink3 : Token.you)
                            .opacity(waiting.isEmpty ? 0.65 : 1).frame(width: 6, height: 6).accessibilityHidden(true)
                        Text(waiting.isEmpty ? AssistantWords.sinceWaited.said : AssistantWords.sinceWaits.said)
                            .font(.tilo(12, .semibold, relativeTo: .caption))
                            .foregroundStyle(waiting.isEmpty ? Token.ink2 : Token.ink).accessibilityAddTraits(.isHeader)
                    }
                    Spacer(minLength: 0)
                    if !waiting.isEmpty {
                        let countLabel = AssistantWords.waitingCount.said(["count": String(waiting.count)])
                        Button { model.openFirstWaiting(preferring: waiting) } label: {
                            HStack(spacing: 5) {
                                Circle().fill(Token.you).frame(width: 6, height: 6).accessibilityHidden(true)
                                Text(countLabel).font(.tilo(11.5, .semibold)).foregroundStyle(Token.ink)
                            }
                            .padding(.horizontal, 10).padding(.vertical, 4).background(Token.youTint, in: Capsule())
                        }
                        .buttonStyle(.plain).accessibilityLabel(countLabel).accessibilityHint(AssistantWords.waitsForAnswer.said)
                    } else {
                        HStack(spacing: 5) {
                            Glyph(.check, side: 12).foregroundStyle(Token.on).accessibilityHidden(true)
                            Text(AssistantWords.sinceAllDone.said).font(.tilo(11.5, .semibold)).foregroundStyle(Token.on)
                        }
                        .padding(.horizontal, 10).padding(.vertical, 4).background(Token.onTint, in: Capsule())
                        .accessibilityElement(children: .combine).accessibilityLabel(AssistantWords.sinceAllDone.said)
                    }
                }
                VStack(alignment: .leading, spacing: 6) {
                    ForEach(ordered.prefix(SinceLeftCard.most)) { line in
                        if line.state == .waiting { waitingRow(line, among: waiting) } else { doneRow(line) }
                    }
                }
                let hiddenWaiting = Array(ordered.dropFirst(SinceLeftCard.most).filter { $0.state == .waiting })
                if !hiddenWaiting.isEmpty {
                    let more = AssistantWords.sinceMore.said(["count": String(hiddenWaiting.count)])
                    Button { model.openFirstWaiting(preferring: hiddenWaiting) } label: { Fine(words: more) }
                        .buttonStyle(.plain).accessibilityLabel(more).accessibilityHint(AssistantWords.waitsForAnswer.said)
                } else if ordered.count > SinceLeftCard.most {
                    Fine(words: AssistantWords.sinceMore.said(["count": String(ordered.count - SinceLeftCard.most)]))
                }
            }
        }
    }

    private func waitingRow(_ line: SinceLeft.Line, among waiting: [SinceLeft.Line]) -> some View {
        let shape = RoundedRectangle(cornerRadius: 10, style: .continuous)
        return Button {
            if let item = line.item { model.show(item, in: .main) } else { model.openFirstWaiting(preferring: waiting) }
        } label: {
            HStack(alignment: .center, spacing: 10) {
                Flow(spacing: 7, lineSpacing: 2) {
                    Text(line.words).font(.tilo(13.5, .medium)).foregroundStyle(Token.ink).lineLimit(2).multilineTextAlignment(.leading)
                    if line.isImportant { ImportantMark() }
                }
                Spacer(minLength: 4)
                Text(AssistantWords.open.said).font(.tilo(11.5, .semibold, relativeTo: .caption)).foregroundStyle(Token.you)
                    .padding(.horizontal, 8).padding(.vertical, 3).background(Token.youTint.opacity(0.65), in: Capsule())
                    .accessibilityHidden(true)
            }
            .padding(.horizontal, 10).padding(.vertical, 8).frame(maxWidth: .infinity, alignment: .leading)
            .background(Token.content, in: shape).contentShape(shape)
        }
        .buttonStyle(.plain).accessibilityLabel(spokenLabel(for: line)).accessibilityHint(AssistantWords.waitsForAnswer.said)
    }

    @ViewBuilder private func doneRow(_ line: SinceLeft.Line) -> some View {
        let row = HStack(alignment: .center, spacing: 7) {
            if line.state == .done { Glyph(.check, side: 12).foregroundStyle(Token.on).accessibilityHidden(true) }
            else { Circle().fill(Token.ink3.opacity(0.65)).frame(width: 5, height: 5).accessibilityHidden(true) }
            Flow(spacing: 7, lineSpacing: 2) {
                Text(line.words).font(.tilo(13.5)).foregroundStyle(Token.ink2).lineLimit(2).multilineTextAlignment(.leading)
                if line.isImportant { ImportantMark() }
            }
            Spacer(minLength: 0)
        }
        .padding(.horizontal, 10).padding(.vertical, 6).frame(maxWidth: .infinity, alignment: .leading)
        .contentShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
        let label = doneLabel(for: line)
        if let item = line.item {
            Button { model.show(item, in: .main) } label: { row }.buttonStyle(.plain).accessibilityLabel(label)
        } else {
            row.accessibilityElement(children: .combine).accessibilityLabel(label)
        }
    }

    private func doneLabel(for line: SinceLeft.Line) -> String {
        switch line.state {
        case .done: "\(spokenLabel(for: line)), \(AssistantWords.done.said)"
        case .takenBack: "\(spokenLabel(for: line)), \(AssistantWords.sinceTakenBack.said)"
        case .waiting: spokenLabel(for: line)
        }
    }

    @ViewBuilder private func quietSection(_ name: String, _ all: [SinceLeft.Line], handledQuietly: Bool) -> some View {
        if !all.isEmpty {
            VStack(alignment: .leading, spacing: 5) {
                Fine(words: name).accessibilityAddTraits(.isHeader)
                VStack(alignment: .leading, spacing: 4) {
                    ForEach(all.prefix(SinceLeftCard.most)) { line in
                        let row = QuietOutcomeLine(words: line.words, handledQuietly: handledQuietly, isImportant: line.isImportant)
                        if let item = line.item {
                            Button { model.show(item, in: .main) } label: { row }.buttonStyle(.plain).accessibilityLabel(spokenLabel(for: line))
                        } else { row }
                    }
                }
                if all.count > SinceLeftCard.most {
                    Fine(words: AssistantWords.sinceMore.said(["count": String(all.count - SinceLeftCard.most)]))
                }
            }
        }
    }

    private func spokenLabel(for line: SinceLeft.Line) -> String {
        line.isImportant ? "\(line.words), \(AssistantWords.important.said)" : line.words
    }
}
