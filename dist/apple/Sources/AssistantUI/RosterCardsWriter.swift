#if os(macOS)
import AppKit
import AssistantCore
import SwiftUI

struct RosterDocumentBar: View {
    let title: String
    var app: String?
    var people: [WriterPeer] = []
    var showsLive = false
    let beside: () -> Void
    var large: (() -> Void)?

    var body: some View {
        ViewThatFits(in: .horizontal) {
            bar(compact: false)
            bar(compact: true)
        }
        .padding(.leading, 9).padding(.trailing, 6).padding(.bottom, 1).frame(height: 34)
        .background(RosterColor.card)
        .overlay(alignment: .bottom) { Rectangle().fill(RosterColor.hairline).frame(height: 1) }
    }

    private func bar(compact: Bool) -> some View {
        HStack(spacing: 6) {
            Canvas { context, _ in
                var path = Path()
                for (y, end) in [(2.6, 8.4), (5, 8.4), (7.4, 5.6)] {
                    path.move(to: .init(x: 1.6, y: y))
                    path.addLine(to: .init(x: end, y: y))
                }
                context.stroke(path, with: .color(RosterColor.mainInk), style: StrokeStyle(lineWidth: 1.6, lineCap: .round))
            }.frame(width: 10, height: 10).frame(width: 18, height: 18)
                .background(RosterColor.main, in: RoundedRectangle(cornerRadius: 5, style: .circular)).accessibilityHidden(true)
            Text(title).font(.roster(size: 12.5, weight: 600)).lineLimit(1)
                .fixedSize(horizontal: !compact, vertical: false)
            if let app, !compact {
                Text(app).font(.system(size: 12.5)).foregroundStyle(RosterColor.ink3).fixedSize()
            }
            if showsLive {
                HStack(spacing: 5) {
                    RosterLiveDot()
                    if !compact { Text("Live").font(.roster(size: 12, weight: 500)) }
                }
                .padding(.leading, 7).padding(.trailing, compact ? 7 : 9).frame(height: 22)
                .foregroundStyle(RosterColor.live).background(RosterColor.liveTint, in: Capsule(style: .circular))
                .padding(.leading, 2)
            }
            Spacer(minLength: 0)
            if !compact {
                ForEach(people.indices, id: \.self) { i in person(people[i]) }
                Rectangle().fill(RosterColor.hairline).frame(width: 1, height: 16).padding(.horizontal, 3)
            }
            button("Open beside", icon: "pr", compact: compact, action: beside)
            if let large { button("Open large", icon: "max", compact: compact, action: large) }
        }.foregroundStyle(RosterColor.ink)
    }

    private func person(_ peer: WriterPeer) -> some View {
        HStack(spacing: 5) {
            if peer.isPerson {
                Text(peer.initials).font(.roster(size: 8, weight: 600))
                    .foregroundStyle(RosterColor.meInk).frame(width: 18, height: 18)
                    .background(RosterColor.me, in: Circle())
            } else {
                RosterPresenceMark(.working, size: 11)
                    .foregroundStyle(RosterColor.live).frame(width: 16, height: 16)
                    .background(RosterColor.liveTint, in: RoundedRectangle(cornerRadius: 5, style: .circular))
            }
            Text(peer.name).font(.roster(size: 12, weight: 500))
            Text(peer.isPerson ? "you" : "agent").foregroundStyle(RosterColor.ink3)
        }
        .font(.system(size: 12)).lineLimit(1).fixedSize()
        .padding(.leading, 3).padding(.trailing, 8).frame(height: 22)
        .overlay { Capsule(style: .circular).strokeBorder(RosterColor.hairline, lineWidth: 1) }
        .accessibilityElement(children: .combine)
    }

    private func button(_ label: LocalizedStringKey, icon: String, compact: Bool, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            HStack(spacing: 5) {
                RosterIcon(icon, size: 14)
                if !compact { Text(label).font(.roster(size: 12, weight: 500)) }
            }.fixedSize().padding(.leading, 5).padding(.trailing, 6).frame(height: 24).contentShape(Rectangle())
        }
        .buttonStyle(.plain).foregroundStyle(RosterColor.ink2)
        .accessibilityLabel(Text(label)).help(Text(label))
    }
}

/// A source's read-only Writer projection. Mounted documents use Writer's actual editor.
struct RosterWriterPreview: View {
    let title: String
    let app: String
    let people: [WriterPeer]
    let blocks: [WriterBlock]

    var body: some View {
        VStack(spacing: 0) {
            ribbon
            GeometryReader { bounds in
                let width = min(612, max(0, bounds.size.width - 20))
                VStack(alignment: .leading, spacing: 0) {
                    Text(title).font(.system(size: 19, weight: .bold)).tracking(-0.228)
                        .frame(minHeight: 24, alignment: .leading)
                    ForEach(blocks.indices, id: \.self) { i in
                        let block = blocks[i]
                        if !block.heading.isEmpty {
                            Text(block.heading).font(.system(size: 13, weight: .bold))
                                .frame(minHeight: 18).padding(.top, 10).padding(.bottom, 2)
                        }
                        RosterCardParagraph(text: block.text, fresh: block.fresh, caret: block.caret,
                                            ownCaret: people.contains { $0.name == block.caret && $0.isPerson })
                    }
                }
                .padding(.horizontal, min(56, width * 0.095)).padding(.top, 18)
                .frame(width: width, alignment: .leading)
                .frame(minHeight: max(260, bounds.size.height - 11), alignment: .topLeading)
                .foregroundStyle(RosterColor.ink)
                .background(RosterColor.paper, in: UnevenRoundedRectangle(topLeadingRadius: 3, topTrailingRadius: 3, style: .circular))
                .overlay { UnevenRoundedRectangle(topLeadingRadius: 3, topTrailingRadius: 3, style: .circular).inset(by: -0.5).stroke(RosterColor.hairline, lineWidth: 1) }
                .rosterShadow(.page, cornerRadius: 3)
                .frame(maxWidth: .infinity, alignment: .top).padding(.top, 11)
            }.background(RosterColor.canvas).clipped()
        }
    }

    private var ribbon: some View {
        HStack(spacing: 1) {
            HStack(spacing: 5) {
                Text("Body")
                RosterIcon("cd", size: 13, strokeWidth: 2)
            }
            .padding(.leading, 7).padding(.trailing, 5).frame(height: 20)
            .overlay { RoundedRectangle(cornerRadius: 5, style: .circular).strokeBorder(RosterColor.hairline, lineWidth: 1) }
            .padding(.trailing, 5)
            Text("B").font(.system(size: 12, weight: .bold)).frame(width: 22, height: 20)
            Text("I").font(.custom("Georgia-Italic", size: 12)).frame(width: 22, height: 20)
            Text("U").underline().font(.system(size: 12)).frame(width: 22, height: 20)
            Rectangle().fill(RosterColor.hairline).frame(width: 1, height: 13).padding(.horizontal, 6)
            RosterIcon("list", size: 13).frame(width: 22, height: 20)
            RosterIcon("olist", size: 13).frame(width: 22, height: 20)
            Spacer(minLength: 0)
            Text("100%").monospacedDigit().foregroundStyle(RosterColor.ink3)
        }
        .font(.system(size: 11.5)).foregroundStyle(RosterColor.ink2)
        .padding(.horizontal, 10).padding(.bottom, 1).frame(height: 26)
        .background(RosterColor.card)
        .overlay(alignment: .bottom) { Rectangle().fill(RosterColor.hairline).frame(height: 1) }
        .accessibilityHidden(true)
    }
}

/// TextKit supplies both the wrapped paragraph and the exact trailing glyph position, so a
/// collaborator's caret follows their edit as the stream changes and the window resizes.
struct RosterCardParagraph: NSViewRepresentable {
    let text: String
    var fontSize: CGFloat = 12.5
    var lineHeight: CGFloat = 19
    var ink: Color = RosterColor.ink
    var fresh: String = ""
    var caret: String?
    var ownCaret = false

    func makeNSView(context: Context) -> ParagraphView { ParagraphView() }

    func updateNSView(_ view: ParagraphView, context: Context) {
        let paragraph = NSMutableParagraphStyle()
        paragraph.lineBreakMode = .byWordWrapping
        paragraph.minimumLineHeight = lineHeight
        paragraph.maximumLineHeight = lineHeight
        let all = NSMutableAttributedString(string: text + fresh, attributes: [
            .font: NSFont.systemFont(ofSize: fontSize), .foregroundColor: NSColor(ink), .paragraphStyle: paragraph,
        ])
        if !fresh.isEmpty {
            all.addAttribute(.backgroundColor, value: NSColor(RosterColor.liveWash),
                             range: NSRange(location: (text as NSString).length, length: (fresh as NSString).length))
        }
        view.configure(all, caret: caret, ownCaret: ownCaret, lineHeight: lineHeight)
        let label = caret.map { "\(text)\(fresh), \($0)" } ?? (text + fresh)
        view.setAccessibilityValue(label)
    }

    func sizeThatFits(_ proposal: ProposedViewSize, nsView: ParagraphView, context: Context) -> CGSize? {
        guard let width = proposal.width, width.isFinite else { return nil }
        return .init(width: width, height: nsView.height(width: width))
    }

    final class ParagraphView: NSView {
        private let storage = NSTextStorage()
        private let layoutManager = NSLayoutManager()
        private let container = NSTextContainer(containerSize: .zero)
        private var caret: String?
        private var ownCaret = false
        private var lineHeight: CGFloat = 19

        override init(frame: NSRect) {
            super.init(frame: frame)
            layoutManager.usesFontLeading = false
            storage.addLayoutManager(layoutManager)
            layoutManager.addTextContainer(container)
            container.lineFragmentPadding = 0
            setAccessibilityElement(true)
            setAccessibilityRole(.staticText)
            setAccessibilityEnabled(true)
        }
        required init?(coder: NSCoder) { fatalError("init(coder:) is unsupported") }
        override var isFlipped: Bool { true }

        func configure(_ text: NSAttributedString, caret: String?, ownCaret: Bool, lineHeight: CGFloat) {
            if !storage.isEqual(to: text) {
                storage.setAttributedString(text)
                invalidateIntrinsicContentSize()
            }
            self.caret = caret
            self.ownCaret = ownCaret
            self.lineHeight = lineHeight
            needsDisplay = true
        }

        fileprivate func height(width: CGFloat) -> CGFloat {
            container.containerSize = .init(width: max(1, width), height: .greatestFiniteMagnitude)
            layoutManager.ensureLayout(for: container)
            return max(lineHeight, ceil(layoutManager.usedRect(for: container).height))
        }

        override func draw(_ dirtyRect: NSRect) {
            _ = height(width: bounds.width)
            let range = layoutManager.glyphRange(for: container)
            layoutManager.drawBackground(forGlyphRange: range, at: .zero)
            layoutManager.drawGlyphs(forGlyphRange: range, at: .zero)
            guard let caret, !caret.isEmpty else { return }
            let last: CGRect = range.length > 0
                ? layoutManager.lineFragmentUsedRect(forGlyphAt: NSMaxRange(range) - 1, effectiveRange: nil)
                : CGRect(origin: .zero, size: .init(width: 0, height: lineHeight))
            let x = last.maxX, y = last.midY - 8
            let fill = NSColor(ownCaret ? RosterColor.me : RosterColor.live)
            fill.setFill()
            NSBezierPath(roundedRect: .init(x: x, y: y, width: 2, height: 17), xRadius: 1, yRadius: 1).fill()
            let title = NSAttributedString(string: caret, attributes: [
                .font: NSFont.roster(size: 9.5, weight: 600),
                .foregroundColor: NSColor(ownCaret ? RosterColor.meInk : RosterColor.liveOn),
            ])
            let label = CGRect(x: x + 5, y: y + 1, width: ceil(title.size().width) + 10, height: 14)
            NSBezierPath(roundedRect: label, xRadius: 4, yRadius: 4).fill()
            title.draw(at: CGPoint(x: label.minX + 5, y: label.midY - title.size().height / 2))
        }
    }
}
#endif
