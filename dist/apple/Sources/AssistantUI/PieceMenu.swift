import AssistantCore
import SwiftUI

#if os(macOS)
import AppKit
#else
import UIKit
#endif

/// A piece's words as its menu takes them: what Copy puts on the pasteboard, and what Select
/// text lays out for a person to mark a part of.
public struct PieceWords: Identifiable, Equatable, Sendable {
    /// The piece they are the words of.
    public var id: Item.ID
    /// Markdown, as the piece holds it.
    public var text: String
    /// Whether the words are laid out to quote a part of them: Quote in the piece's menu.
    public var quotes = false

    public init(of piece: Item.ID, _ text: String) {
        self.id = piece
        self.text = text
    }

    /// The words as plain text, every line where it stood.
    public var plain: String { Markdown.copied(text) }
}

/// What a person can do with a piece's words, in the order the piece's menu offers it.
public enum PieceAction: CaseIterable, Sendable {
    case reply, quote, copy, selectText

    var words: AssistantWords {
        switch self {
        case .reply: .reply
        case .quote: .quote
        case .copy: .copy
        case .selectText: .selectText
        }
    }
}

extension AssistantModel {
    public func take(_ action: PieceAction, of words: PieceWords, in chat: Chat? = nil, selectedText: String? = nil) {
        let marked = selectedText?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        switch action {
        case .reply:
            reply(to: words.id, saying: words.text, in: chat)
        case .quote:
            if !marked.isEmpty { reply(to: words.id, saying: words.text, part: marked, in: chat) }
            else { var laid = words; laid.quotes = true; selecting = laid }
        case .copy:
            let toCopy = marked.isEmpty ? words.plain : marked
            #if os(macOS)
            pasteboard.clearContents(); pasteboard.setString(toCopy, forType: .string)
            #else
            pasteboard.string = toCopy
            #endif
        case .selectText:
            selecting = words
        }
    }
}

@MainActor
final class MarkedWords {
    #if os(macOS)
    weak var view: SecondButtonView?
    #endif
    func read() -> String? {
        #if os(macOS)
        view?.markedInPiece()
        #else
        nil
        #endif
    }
}

struct PieceMenu: ViewModifier {
    let words: PieceWords?
    var marks = false
    var answersInPlace = true
    @Environment(AssistantModel.self) private var model
    @State private var marked = MarkedWords()

    private var answeredIn: Chat? { answersInPlace ? nil : model.chat }

    func body(content: Content) -> some View {
        if let words {
            content
                .modifier(PieceHandling(words: words, marks: marks, answeredIn: answeredIn, marked: marked))
                .accessibilityAction(named: Text(AssistantWords.reply.said)) { model.reply(to: words.id, saying: words.text, in: answeredIn) }
                .accessibilityAction(named: Text(AssistantWords.quote.said)) { model.take(.quote, of: words, in: answeredIn) }
                .contextMenu {
                    ForEach(PieceAction.allCases, id: \.self) { action in
                        Button(action.words.said) { model.take(action, of: words, in: answeredIn) }
                    }
                }
                .modifier(PieceHover(words: words, answersInPlace: answersInPlace, marked: marks ? marked : nil))
        } else {
            content
        }
    }
}

private struct PieceHandling: ViewModifier {
    let words: PieceWords
    let marks: Bool
    let answeredIn: Chat?
    let marked: MarkedWords
    @Environment(AssistantModel.self) private var model

    func body(content: Content) -> some View {
        #if os(macOS)
        let rows: [SecondButtonView.Row]? = marks ? PieceAction.allCases.map { action in
            SecondButtonView.Row(title: action.words.said,
                                 selectedTitle: action == .quote ? AssistantWords.quoteSelection.said : nil) { selected in
                model.take(action, of: words, in: answeredIn, selectedText: selected)
            }
        } : nil
        content.modifier(MarkedInPlace(plainText: words.plain, rows: rows, marked: marked))
        #else
        content
            .contentShape(.contextMenuPreview, RoundedRectangle(cornerRadius: Measure.bubbleRadius))
            .modifier(SwipeToReply { model.reply(to: words.id, saying: words.text, in: answeredIn) })
        #endif
    }
}

/// A piece's words laid out for a person to mark a part of them and copy it: the system's own
/// text view, with its handles and its menu on an iPhone and a drag on a Mac. Nothing in it can
/// be changed.
struct SelectTextSheet: View {
    let words: PieceWords
    @Environment(\.dismiss) private var dismiss
    @Environment(AssistantModel.self) private var model
    /// The part of the words that is marked now. Empty: none is.
    @State private var marked = ""

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack {
                Text((words.quotes ? AssistantWords.selectToQuote : AssistantWords.selectText).said).font(.title15).foregroundStyle(Token.ink).accessibilityAddTraits(.isHeader)
                Spacer(minLength: 0)
                // With words marked, they can be answered: Quote puts them above the field.
                Button(AssistantWords.quote.said) { quote() }
                    .buttonStyle(.plain)
                    .font(.small12)
                    .foregroundStyle(marked.isEmpty ? Token.ink3 : Token.ink)
                    .disabled(marked.isEmpty)
                    .padding(.trailing, 10)
                Button {
                    dismiss()
                } label: {
                    Glyph(.x).contentShape(Rectangle().inset(by: -6))
                }
                .buttonStyle(.plain)
                .foregroundStyle(Token.ink3)
                .keyboardShortcut(.cancelAction)
                .accessibilityLabel(AssistantWords.close.said)
            }
            SelectableWords(words: words.plain, marked: $marked, quote: quote)
        }
        .padding(16)
        #if os(macOS)
        .frame(minWidth: 320, idealWidth: 460, minHeight: 260, idealHeight: 380)
        #else
        // Under the sheet's own handle, and as wide and as tall as the sheet stands.
        .padding(.top, 8)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        #endif
        .background(Token.content)
    }

    /// Answer the marked part of the piece: it stands above the field, and the words are put away.
    private func quote() {
        let part = marked.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !part.isEmpty else { return }
        model.reply(to: words.id, saying: words.text, part: part)
        dismiss()
    }
}

#if os(macOS)
/// On a Mac a drag marks a message's words where they stand. Words that can be marked answer the
/// second button with the system's own menu for text, so a view of the app's lies over them
/// and takes the second button alone: `rows` are the menu it opens. Nil: nothing is marked in
/// place, and the piece's own menu answers the second button.
private struct MarkedInPlace: ViewModifier {
    let plainText: String
    let rows: [SecondButtonView.Row]?
    /// Where a press outside the menu reads what is marked of these words.
    var marked: MarkedWords?

    func body(content: Content) -> some View {
        if let rows {
            content
                .textSelection(.enabled)
                .overlay { SecondButton(plainText: plainText, rows: rows, marked: marked).accessibilityHidden(true) }
        } else {
            content
        }
    }
}

/// The Mac's second button over a message: see `SecondButtonView`.
struct SecondButton: NSViewRepresentable {
    let plainText: String
    let rows: [SecondButtonView.Row]
    var marked: MarkedWords?

    func makeNSView(context: Context) -> SecondButtonView {
        SecondButtonView()
    }

    func updateNSView(_ view: SecondButtonView, context: Context) {
        view.plainText = plainText
        view.rows = rows
        marked?.view = view
    }
}

/// A view that lies over a message and takes two presses alone: the second button, and Control
/// with a click. For those it opens the message's menu. Every other press goes past it to the
/// words under it, so a click and a drag reach them as if it were not there.
final class SecondButtonView: NSView {
    /// One row of the menu: what it says (and optional title when text is highlighted) and what it does.
    struct Row {
        let title: String
        let selectedTitle: String?
        let act: (_ selectedText: String?) -> Void

        init(title: String, selectedTitle: String? = nil, act: @escaping (_ selectedText: String?) -> Void) {
            self.title = title
            self.selectedTitle = selectedTitle
            self.act = act
        }
    }

    var plainText: String = ""
    var rows: [Row] = []
    /// Selection captured at the instant the context menu opens so focus shifts never drop it.
    private var capturedSelection: String?

    override func hitTest(_ point: NSPoint) -> NSView? {
        guard let event = NSApp.currentEvent else { return nil }
        let asksForMenu = event.type == .rightMouseDown
            || (event.type == .leftMouseDown && event.modifierFlags.contains(.control))
        return asksForMenu ? super.hitTest(point) : nil
    }

    func markedInPiece() -> String? { currentSelectedTextInBubble() }

    override func menu(for event: NSEvent) -> NSMenu? {
        let selected = currentSelectedTextInBubble()
        capturedSelection = selected
        let menu = NSMenu()
        for (index, row) in rows.enumerated() {
            let item = NSMenuItem(title: (selected != nil ? row.selectedTitle : nil) ?? row.title,
                                  action: #selector(chose(_:)), keyEquivalent: "")
            item.target = self; item.tag = index; menu.addItem(item)
        }
        return menu
    }

    @objc private func chose(_ item: NSMenuItem) {
        guard rows.indices.contains(item.tag) else { return }
        let selected = capturedSelection; capturedSelection = nil
        rows[item.tag].act(selected)
    }

    private func currentSelectedTextInBubble() -> String? {
        guard let window, let container = superview else { return nil }
        let bubble = window.convertToScreen(convert(bounds, to: nil))
        var visited = Set<ObjectIdentifier>()
        func marked(in object: NSObject, depth: Int) -> String? {
            guard depth < 14, object !== self, visited.insert(ObjectIdentifier(object)).inserted else { return nil }
            let frame: CGRect, children: [Any], selection: String?
            if let view = object as? NSView {
                frame = window.convertToScreen(view.convert(view.bounds, to: nil))
                guard frame.intersects(bubble) else { return nil }
                if let text = view as? NSTextView {
                    let r = text.selectedRange(), s = text.string as NSString
                    selection = r.location != NSNotFound && r.length > 0 && NSMaxRange(r) <= s.length ? s.substring(with: r) : nil
                } else {
                    selection = view.accessibilitySelectedText()
                }
                children = (view.accessibilityChildren() ?? []) + view.subviews
            } else if let el = object as? NSAccessibilityElement {
                frame = el.accessibilityFrame(); selection = el.accessibilitySelectedText(); children = el.accessibilityChildren() ?? []
            } else { return nil }
            if !frame.isEmpty, bubble.insetBy(dx: -2, dy: -2).contains(frame),
               let part = selection?.trimmingCharacters(in: .whitespacesAndNewlines), !part.isEmpty,
               Self.selectionMatches(part, in: plainText) { return part }
            for case let child as NSObject in children { if let found = marked(in: child, depth: depth + 1) { return found } }
            return nil
        }
        if let responder = window.firstResponder as? NSView, let part = marked(in: responder, depth: 0) { return part }
        return marked(in: container, depth: 0)
    }

    static func selectionMatches(_ selection: String, in plainText: String) -> Bool {
        guard !selection.isEmpty, !plainText.isEmpty else { return false }
        if plainText.contains(selection) { return true }
        let spaced = { (t: String) in t.split(whereSeparator: \.isWhitespace).filter { $0 != "•" }.joined(separator: " ") }
        let marked = spaced(selection)
        return !marked.isEmpty && spaced(plainText).contains(marked)
    }
}

/// Words in the system's text view: they can be marked and copied, and not changed.
struct SelectableWords: NSViewRepresentable {
    let words: String
    /// The part that is marked now, told as it changes.
    @Binding var marked: String
    /// Quote the marked part: what the row in the text's own menu does.
    let quote: () -> Void
    @Environment(\.colorScheme) private var scheme

    func makeCoordinator() -> Coordinator {
        Coordinator(self)
    }

    func makeNSView(context: Context) -> NSScrollView {
        let scroll = NSScrollView()
        scroll.drawsBackground = false
        scroll.borderType = .noBorder
        scroll.hasVerticalScroller = true
        scroll.autohidesScrollers = true
        scroll.scrollerStyle = .overlay
        let view = NSTextView(usingTextLayoutManager: false)
        view.isEditable = false
        view.isSelectable = true
        view.isRichText = false
        view.drawsBackground = false
        view.textContainerInset = .zero
        view.textContainer?.lineFragmentPadding = 0
        view.textContainer?.widthTracksTextView = true
        view.isVerticallyResizable = true
        view.isHorizontallyResizable = false
        view.autoresizingMask = [.width]
        view.minSize = .zero
        view.maxSize = NSSize(width: CGFloat.greatestFiniteMagnitude, height: CGFloat.greatestFiniteMagnitude)
        view.delegate = context.coordinator
        scroll.documentView = view
        return scroll
    }

    func updateNSView(_ scroll: NSScrollView, context: Context) {
        context.coordinator.parent = self
        guard let view = scroll.documentView as? NSTextView else { return }
        if view.string != words { view.string = words }
        view.font = PlatformFont.tilo(14)
        view.textColor = Token.ink.platform(scheme)
    }

    /// Hears what is marked, and puts Quote first in the menu the text opens over marked words.
    @MainActor
    final class Coordinator: NSObject, NSTextViewDelegate {
        var parent: SelectableWords

        init(_ parent: SelectableWords) {
            self.parent = parent
        }

        func textViewDidChangeSelection(_ notification: Notification) {
            guard let view = notification.object as? NSTextView else { return }
            let part = (view.string as NSString).substring(with: view.selectedRange())
            if parent.marked != part { parent.marked = part }
        }

        func textView(_ view: NSTextView, menu: NSMenu, for event: NSEvent, at charIndex: Int) -> NSMenu? {
            guard view.selectedRange().length > 0 else { return menu }
            let item = NSMenuItem(title: AssistantWords.quote.said, action: #selector(quoted), keyEquivalent: "")
            item.target = self
            menu.insertItem(item, at: 0)
            return menu
        }

        @objc private func quoted() {
            parent.quote()
        }
    }
}
#else
/// Words in the system's text view: they can be marked and copied, and not changed.
struct SelectableWords: UIViewRepresentable {
    let words: String
    /// The part that is marked now, told as it changes.
    @Binding var marked: String
    /// Quote the marked part: what the row in the text's own menu does.
    let quote: () -> Void
    @Environment(\.colorScheme) private var scheme

    func makeCoordinator() -> Coordinator {
        Coordinator(self)
    }

    func makeUIView(context: Context) -> UITextView {
        let view = UITextView()
        view.isEditable = false
        view.isSelectable = true
        view.backgroundColor = .clear
        view.textContainerInset = .zero
        view.textContainer.lineFragmentPadding = 0
        view.alwaysBounceVertical = true
        view.delegate = context.coordinator
        return view
    }

    func updateUIView(_ view: UITextView, context: Context) {
        context.coordinator.parent = self
        if view.text != words { view.text = words }
        view.font = PlatformFont.tilo(14)
        view.textColor = Token.ink.platform(scheme)
    }

    /// Hears what is marked, and puts Quote first in the menu the system opens over marked words.
    @MainActor
    final class Coordinator: NSObject, UITextViewDelegate {
        var parent: SelectableWords

        init(_ parent: SelectableWords) {
            self.parent = parent
        }

        func textViewDidChangeSelection(_ view: UITextView) {
            let range = view.selectedRange
            let part = range.length > 0 ? ((view.text ?? "") as NSString).substring(with: range) : ""
            if parent.marked != part { parent.marked = part }
        }

        func textView(_ view: UITextView, editMenuForTextIn range: NSRange, suggestedActions: [UIMenuElement]) -> UIMenu? {
            guard range.length > 0 else { return nil }
            let quote = UIAction(title: AssistantWords.quote.said) { [weak self] _ in self?.parent.quote() }
            return UIMenu(children: [quote] + suggestedActions)
        }
    }
}
#endif
