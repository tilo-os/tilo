#if os(macOS)
import AssistantCore
import QuickLook
import SwiftUI

/// Roster frame around each resource. The normal source supplies the live renderer; a
/// source with a typed projection can also show the contents without mounting an app.
struct RosterLiveCard: View {
    let thing: LiveThing
    let item: Item
    var allowsInline = true
    @Environment(AssistantModel.self) private var model
    @Environment(\.liveThingView) private var draw
    @Environment(\.liveStageView) private var drawStage
    @State private var openedLarge = false
    @State private var file: URL?

    private var isNewest: Bool {
        model.liveThings(in: thing.chat).first { $0.mountKey == thing.mountKey }.map { $0.id == thing.id } ?? true
    }

    var body: some View {
        let shown = model.withLiveTitle(thing)
        Group {
            if allowsInline, isNewest, !model.isStaged(thing) {
                switch shown.preview {
                case let .mail(to, address, subject, paragraphs, attachment):
                    mail(to: to, address: address, subject: subject, paragraphs: paragraphs, attachment: attachment)
                case let .change(branch, added, removed, files, testsPassed, state):
                    change(title: shown.called, branch: branch, added: added, removed: removed, files: files,
                           testsPassed: testsPassed, state: state)
                case let .writer(app, people, _):
                    document(shown, app: app, people: people)
                case nil:
                    document(shown, app: shown.appName, people: [])
                }
            } else {
                RosterDocumentBar(title: shown.called, beside: { model.splitIntoStage(shown) })
                    .background(RosterColor.card, in: RoundedRectangle(cornerRadius: 8, style: .circular))
            }
        }
        .quickLookPreview($file)
        .sheet(isPresented: $openedLarge) {
            VStack(spacing: 0) {
                HStack {
                    Text(shown.called).font(.roster(size: 13, weight: 600))
                    Spacer()
                    Button { openedLarge = false } label: { RosterIcon("x", size: 16) }
                        .buttonStyle(.plain).accessibilityLabel(Text("Close")).keyboardShortcut(.cancelAction)
                }.padding(.horizontal, 14).frame(height: 36)
                Rectangle().fill(RosterColor.hairline).frame(height: 1)
                contents(shown, renderer: drawStage ?? draw)
            }
            .foregroundStyle(RosterColor.ink)
            .frame(minWidth: 660, idealWidth: 900, minHeight: 450, idealHeight: 640)
            .background(RosterColor.card)
        }
    }

    private func document(_ shown: LiveThing, app: String?, people: [WriterPeer]) -> some View {
        VStack(spacing: 0) {
            RosterDocumentBar(title: shown.called, app: app, people: people, showsLive: shown.preview != nil,
                              beside: { model.splitIntoStage(shown) }, large: { openedLarge = true })
            if !openedLarge {
                contents(shown, renderer: draw)
            }
        }
        .frame(maxWidth: .infinity)
        .frame(height: shown.preview != nil ? 265 : nil, alignment: .top)
        .background(RosterColor.canvas)
        .clipShape(RoundedRectangle(cornerRadius: 12, style: .circular))
        .overlay { RoundedRectangle(cornerRadius: 12, style: .circular).inset(by: -0.5).stroke(RosterColor.border, lineWidth: 1).allowsHitTesting(false) }
        .rosterShadow(.m, cornerRadius: 12)
        .rosterLandmark("card.writer")
    }

    @ViewBuilder private func contents(_ shown: LiveThing, renderer: (@MainActor (LiveThing) -> AnyView)?) -> some View {
        if let renderer {
            renderer(shown)
                .frame(maxWidth: .infinity, maxHeight: shown.sizesItself && !openedLarge ? LiveThingPlace.maxInlineViewHeight : nil, alignment: .top)
                .clipped()
        } else if case let .writer(app, people, blocks) = shown.preview {
            RosterWriterPreview(title: shown.called, app: app, people: people, blocks: blocks)
        } else {
            Text(AssistantWords.liveThing.said).font(.system(size: 12.5)).foregroundStyle(RosterColor.ink3)
                .frame(maxWidth: .infinity, minHeight: 80)
        }
    }

    private func mail(to: String, address: String, subject: String, paragraphs: [String], attachment: String?) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            Grid(alignment: .leading, horizontalSpacing: 0, verticalSpacing: 3) {
                GridRow(alignment: .top) {
                    Text("To").foregroundStyle(RosterColor.ink3).frame(width: 56, height: 18, alignment: .leading)
                    let recipient = Text(to).font(.roster(size: 12.5, weight: 500))
                    let email = Text(address.isEmpty ? "" : ", " + address).foregroundColor(RosterColor.ink3)
                    Text("\(recipient)\(email)")
                        .frame(minHeight: 18, alignment: .leading)
                }
                GridRow(alignment: .top) {
                    Text("Subject").foregroundStyle(RosterColor.ink3).frame(minHeight: 18)
                    Text(subject).font(.roster(size: 12.5, weight: 500)).frame(minHeight: 18, alignment: .leading)
                }
            }
            .font(.system(size: 12.5)).padding(.horizontal, 14).padding(.top, 8).padding(.bottom, 7)
            Rectangle().fill(RosterColor.hairline).frame(height: 1)
            VStack(alignment: .leading, spacing: 5) {
                ForEach(paragraphs.indices, id: \.self) { i in
                    RosterCardParagraph(text: paragraphs[i], fontSize: 13, lineHeight: 19)
                }
            }.padding(.horizontal, 14).padding(.top, 8).padding(.bottom, 2)
            ViewThatFits(in: .horizontal) {
                HStack(spacing: 6) {
                    if let attachment { attachmentChip(attachment) }
                    Spacer(minLength: 2)
                    offers(quietFirst: true)
                }
                VStack(alignment: .leading, spacing: 6) {
                    if let attachment { attachmentChip(attachment) }
                    Flow(spacing: 6, lineSpacing: 4) { offers(quietFirst: true) }
                }
            }
            .padding(.leading, 14).padding(.trailing, 10).padding(.top, 7).padding(.bottom, 10)
        }.rosterCardFrame().rosterLandmark("card.mail")
    }

    @ViewBuilder private func attachmentChip(_ name: String) -> some View {
        let chip = HStack(spacing: 6) {
            RosterIcon("sheet", size: 14).foregroundStyle(RosterColor.ink2)
            Text(name).font(.roster(size: 12, weight: 500)).lineLimit(1)
        }
        .padding(.leading, 7).padding(.trailing, 9).frame(height: 26)
        .background(RosterColor.bubble, in: RoundedRectangle(cornerRadius: 7, style: .circular))
        if let attachment = item.message?.attachments.first(where: { $0.name == name }) {
            Button {
                Task { file = await model.file(of: attachment.id) }
            } label: { chip }
            .buttonStyle(.plain)
            .accessibilityLabel("\(AssistantWords.attachment.said): \(name)")
        } else {
            chip
        }
    }

    private func change(title: String, branch: String, added: Int, removed: Int, files: Int, testsPassed: Int, state: String) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 8) {
                RosterCardGlyph("pr2")
                Text(title).font(.roster(size: 13.5, weight: 600)).fixedSize(horizontal: false, vertical: true)
                Spacer(minLength: 0)
                HStack(spacing: 5) {
                    RosterIcon("eye", size: 13, strokeWidth: 2)
                    Text(state).font(.roster(size: 12, weight: 500))
                }.padding(.leading, 7).padding(.trailing, 9).frame(height: 22)
                    .foregroundStyle(RosterColor.accent).background(RosterColor.accentTint, in: Capsule(style: .circular))
            }
            Flow(spacing: 14, lineSpacing: 4) {
                HStack(spacing: 5) {
                    RosterIcon("branch", size: 12)
                    Text(branch).font(.custom("Menlo-Regular", fixedSize: 11.5)).lineLimit(1)
                }
                .padding(.leading, 6).padding(.trailing, 8).frame(height: 22)
                .foregroundStyle(RosterColor.ink).background(RosterColor.bubble, in: RoundedRectangle(cornerRadius: 6, style: .circular))
                HStack(spacing: 5) {
                    Text("+\(added)").foregroundStyle(RosterColor.live).font(.roster(size: 12.5, weight: 600)).monospacedDigit()
                    Text("−\(removed)").foregroundStyle(RosterColor.neg).font(.roster(size: 12.5, weight: 600)).monospacedDigit()
                    Text("in \(files) files")
                }.frame(height: 22)
                HStack(spacing: 5) {
                    RosterIcon("check", size: 14).foregroundStyle(RosterColor.live)
                    Text("\(testsPassed) tests passed")
                }.frame(height: 22)
            }
            .font(.system(size: 12.5)).foregroundStyle(RosterColor.ink2).padding(.top, 9)
            if !item.offers.isEmpty {
                Flow(spacing: 6, lineSpacing: 4) { offers() }.padding(.top, 11)
            }
        }
        .padding(.leading, 14).padding(.trailing, 12).padding(.top, 11).padding(.bottom, 12)
        .rosterCardFrame().rosterLandmark("card.pull")
    }

    @ViewBuilder private func offers(quietFirst: Bool = false) -> some View {
        ForEach(item.offers) { offer in
            Button(offer.title) { model.press(offer.id, of: item.id, in: thing.chat) }
                .buttonStyle(RosterCardButtonStyle(kind: offer.isMain ? .primary
                    : quietFirst && item.offers.count > 2 && offer.id == item.offers.first?.id ? .quiet : .secondary))
        }
    }
}

struct RosterCardGlyph: View {
    let name: String
    init(_ name: String) { self.name = name }
    var body: some View {
        RosterIcon(name, size: 12).foregroundStyle(RosterColor.ink2).frame(width: 18, height: 18)
            .background(RosterColor.tile, in: RoundedRectangle(cornerRadius: 5.5, style: .circular))
    }
}

struct RosterCardButtonStyle: ButtonStyle {
    enum Kind { case primary, secondary, quiet }
    var kind: Kind = .secondary
    var picturedActive = false
    @Environment(\.isEnabled) private var enabled
    func makeBody(configuration: Configuration) -> some View {
        let active = enabled || picturedActive
        let fill = !active ? RosterColor.tile : kind == .primary ? RosterColor.btn : kind == .secondary ? RosterColor.card : .clear
        let ink = !active ? RosterColor.ink3 : kind == .primary ? RosterColor.btnInk : kind == .quiet ? RosterColor.ink2 : RosterColor.ink
        configuration.label.font(.roster(size: 12.5, weight: 500)).lineLimit(1).fixedSize()
            .padding(.horizontal, 12).frame(height: 28)
            .foregroundStyle(ink).background(fill, in: RoundedRectangle(cornerRadius: 8, style: .circular))
            .overlay { if active && kind == .secondary { RoundedRectangle(cornerRadius: 8, style: .circular).strokeBorder(RosterColor.border, lineWidth: 1) } }
            .contentShape(Rectangle())
            .opacity(configuration.isPressed ? 0.75 : 1)
    }
}

extension View {
    func rosterCardFrame() -> some View {
        frame(maxWidth: 548, alignment: .leading).foregroundStyle(RosterColor.ink)
            .background(RosterColor.card, in: RoundedRectangle(cornerRadius: 14, style: .circular))
            .overlay { RoundedRectangle(cornerRadius: 14, style: .circular).strokeBorder(RosterColor.border, lineWidth: 1).allowsHitTesting(false) }
            .rosterShadow(.s, cornerRadius: 14)
    }
}

/// A single frame of the sub-agent's terminal stream; the inspector supplies each new frame.
struct RosterTerminalScreen: View {
    let lines: [String]
    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            ForEach(lines.indices, id: \.self) { i in
                line(lines[i]).frame(height: 12.5, alignment: .leading)
            }
        }
        .font(.custom("Menlo-Regular", fixedSize: 8.5)).lineLimit(1)
        .padding(.horizontal, 11).padding(.vertical, 9)
        .frame(maxWidth: .infinity, alignment: .leading).frame(height: 118, alignment: .topLeading)
        .background(RosterColor.term)
        .overlay(alignment: .topTrailing) {
            RosterLiveDot(size: 6).padding(6).accessibilityHidden(true)
        }
        .clipShape(RoundedRectangle(cornerRadius: 9, style: .circular))
        .overlay { RoundedRectangle(cornerRadius: 9, style: .circular).inset(by: -0.5).stroke(RosterColor.border, lineWidth: 1) }
        .accessibilityElement(children: .combine)
    }

    private func line(_ words: String) -> Text {
        let parts = words.split(separator: " ", maxSplits: 1, omittingEmptySubsequences: false)
        let prefix = String(parts.first ?? "")
        let tone: Color = switch prefix {
        case "PASS": RosterColor.termOk
        case "$", "RUNS", "▍": RosterColor.termInk
        default: RosterColor.termDim
        }
        let status = Text(prefix).foregroundColor(tone)
        let output = Text(String(words.dropFirst(prefix.count))).foregroundColor(RosterColor.termDim)
        return Text("\(status)\(output)")
    }
}
#endif
