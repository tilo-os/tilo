import AssistantCore
import SwiftUI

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
    @Environment(\.accessibilityReduceMotion) private var reduced; @Environment(\.colorScheme) private var scheme
    @State private var overPiece = false; @State private var overBar = false; @State private var shows = false
    @State private var settling: Task<Void, Never>?; @State private var copied = false

    func body(content: Content) -> some View {
        content.onHover { overPiece = $0; settle() }
            .overlay(alignment: .topTrailing) { if shows || pictured { bar.offset(x: -6, y: -18).onHover { overBar = $0; settle() }.transition(.opacity) } }
    }

    private func settle() {
        settling?.cancel(); let wanted = overPiece || overBar; guard wanted != shows else { return }
        settling = Task {
            try? await Task.sleep(for: .milliseconds(wanted ? 140 : 180)); guard !Task.isCancelled else { return }
            if reduced { shows = wanted } else { withAnimation(.easeOut(duration: Motion.fast)) { shows = wanted } }
        }
    }

    private var bar: some View {
        let targetChat = answersInPlace ? nil : model.chat
        return HStack(spacing: 0) {
            press(AssistantWords.reply.said, { model.take(.reply, of: words, in: targetChat) }) { Drawn(.reply, side: 14, grows: false) }
            press(AssistantWords.quote.said, { model.take(.quote, of: words, in: targetChat, selectedText: marked?.read()) }) { Drawn(.quote, side: 14, grows: false) }
            press(AssistantWords.copy.said, { model.take(.copy, of: words, selectedText: marked?.read()); copied = true; Task { try? await Task.sleep(for: .seconds(1.2)); copied = false } }) {
                if copied { Glyph(.check, side: 14, grows: false).foregroundStyle(Token.on) } else { Drawn(.copy, side: 14, grows: false) }
            }
        }.padding(2).bordered(Token.lifted, radius: 8).shadow(color: Token.shadowFar.color(scheme), radius: 6, y: 2).accessibilityHidden(true)
    }

    private func press<Face: View>(_ tip: String, _ act: @escaping () -> Void, @ViewBuilder sign: () -> Face) -> some View {
        Button(action: act) { sign().frame(width: 26, height: 24).contentShape(Rectangle()) }.buttonStyle(BarPress()).help(tip)
    }
}

private struct BarPress: ButtonStyle { func makeBody(configuration: Configuration) -> some View { BarPressBody(configuration: configuration) } }
private struct BarPressBody: View {
    let configuration: ButtonStyle.Configuration; @State private var hovered = false
    var body: some View {
        configuration.label.foregroundStyle(hovered ? Token.ink : Token.ink2)
            .background(hovered ? Token.raised : Token.clear, in: RoundedRectangle(cornerRadius: 6, style: .continuous))
            .opacity(configuration.isPressed ? 0.6 : 1).onHover { hovered = $0 }
    }
}
#endif
