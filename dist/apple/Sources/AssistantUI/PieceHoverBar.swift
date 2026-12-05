import AssistantCore
import SwiftUI
#if os(macOS)
import AppKit
#endif

struct PieceHover: ViewModifier {
    let words: PieceWords?; var answersInPlace = true; var marked: MarkedWords?
    func body(content: Content) -> some View {
        #if os(macOS)
        if let words { content.modifier(HoverBar(words: words, answersInPlace: answersInPlace, marked: marked)) } else { content }
        #else
        content
        #endif
    }
}

extension EnvironmentValues {
    @Entry var picturesPieceBar = false
}

#if os(macOS)
private struct HoverBar: ViewModifier {
    let words: PieceWords; let answersInPlace: Bool; let marked: MarkedWords?
    @Environment(AssistantModel.self) private var model; @Environment(\.picturesPieceBar) private var pictured
    @Environment(\.rosterHoveredPiece) private var picturedPiece
    @Environment(\.rosterBubbleTone) private var tone
    @Environment(\.rosterTranscriptWidth) private var room
    @Environment(\.accessibilityReduceMotion) private var reduced; @Environment(\.colorScheme) private var scheme
    @State private var overPiece = false; @State private var overBar = false; @State private var shows = false
    @State private var settling: Task<Void, Never>?; @State private var copied = false

    func body(content: Content) -> some View {
        let pinned = pictured || picturedPiece == words.id
        content.onHover { overPiece = $0; settle() }
            .overlay {
                if shows || pinned {
                    GeometryReader { bounds in
                        let width = bounds.size.width
                        let outside = room - width >= barWidth + 6
                        let onRight = tone == .plain
                        bar(pinned: pinned)
                            .fixedSize()
                            .overlay(alignment: .topLeading) {
                                if pinned {
                                    RosterCursor().offset(x: 28, y: 25).allowsHitTesting(false)
                                }
                            }
                            .onHover { overBar = $0; settle() }
                            .alignmentGuide(.leading) { dimensions in
                                outside ? (onRight ? -width - 6 : dimensions.width + 6) : 0
                            }
                            .frame(maxWidth: .infinity, maxHeight: .infinity,
                                   alignment: outside ? .leading : (onRight ? .topLeading : .topTrailing))
                            .offset(y: outside ? 0 : -25)
                    }
                    .transition(.opacity)
                }
            }
            .zIndex(shows || pinned ? 4 : 0)
    }

    private var barWidth: CGFloat {
        let titles = [AssistantWords.reply.said, AssistantWords.quote.said, AssistantWords.copy.said]
        let font = NSFont.roster(size: 12, weight: 500)
        // Three 14pt symbols, each with a 5pt text gap and 7/8pt button insets.
        return titles.reduce(CGFloat(4 + 2)) { width, title in
            width + 34 + (title as NSString).size(withAttributes: [.font: font]).width
        }
    }

    private func settle() {
        settling?.cancel(); let wanted = overPiece || overBar; guard wanted != shows else { return }
        settling = Task {
            try? await Task.sleep(for: .milliseconds(wanted ? 140 : 180)); guard !Task.isCancelled else { return }
            if reduced { shows = wanted } else { withAnimation(.easeOut(duration: Motion.fast)) { shows = wanted } }
        }
    }

    private func bar(pinned: Bool) -> some View {
        let targetChat = answersInPlace ? nil : model.chat
        return HStack(spacing: 1) {
            press(AssistantWords.reply.said, icon: "i-reply", picked: pinned) {
                model.take(.reply, of: words, in: targetChat)
            }
            press(AssistantWords.quote.said, icon: "i-quote") {
                model.take(.quote, of: words, in: targetChat, selectedText: marked?.read())
            }
            press(AssistantWords.copy.said, icon: copied ? "i-check" : "i-copy") {
                model.take(.copy, of: words, selectedText: marked?.read())
                copied = true
                Task { try? await Task.sleep(for: .seconds(1.2)); copied = false }
            }
        }
        .padding(2)
        .background(RosterColor.card, in: RoundedRectangle(cornerRadius: 9, style: .circular))
        .overlay { RoundedRectangle(cornerRadius: 9, style: .circular).inset(by: -0.5).stroke(RosterColor.border, lineWidth: 1) }
        .rosterShadow(.m, cornerRadius: 9)
        .rosterLandmark("transcript.actions")
        .accessibilityHidden(true)
    }

    private func press(_ title: String, icon: String, picked: Bool = false, act: @escaping () -> Void) -> some View {
        Button(action: act) {
            HStack(spacing: 5) {
                RosterIcon(icon, size: 14)
                RosterLabel(title, size: 12, weight: 500)
            }.padding(.leading, 7).padding(.trailing, 8).frame(height: 24).contentShape(Rectangle())
        }.buttonStyle(BarPress(picked: picked)).help(title)
    }
}

private struct BarPress: ButtonStyle {
    let picked: Bool
    func makeBody(configuration: Configuration) -> some View { BarPressBody(configuration: configuration, picked: picked) }
}
private struct BarPressBody: View {
    let configuration: ButtonStyle.Configuration
    let picked: Bool
    @State private var hovered = false
    var body: some View {
        configuration.label.foregroundStyle(hovered || picked ? RosterColor.ink : RosterColor.ink2)
            .background(hovered || picked ? RosterColor.hover : Color.clear, in: RoundedRectangle(cornerRadius: 7, style: .circular))
            .opacity(configuration.isPressed ? 0.6 : 1).onHover { hovered = $0 }
    }
}
#endif
