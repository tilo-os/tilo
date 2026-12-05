#if os(macOS)
import AppKit
import AssistantCore

/// The local side of the actions offered in these example conversations.
@MainActor
enum RosterInteractions {
    static func handle(_ source: MemorySource, _ action: MemorySource.Interaction) async {
        switch action {
        case .offer(let press) where press.item == "maya":
            await mail(press.offer.value, source)
        case .answer("maya-answers", let choice):
            await mail(choice.value, source)
        case .offer(let press) where press.item == "run-tests":
            await change(press.offer.value, source)
        case .answer("safari-answers", let choice):
            await change(choice.value, source)
        default:
            break
        }
    }

    private static func items(_ source: MemorySource, in chat: Chat) async -> [Item] {
        var iterator = source.conversation(chat).makeAsyncIterator()
        if case .all(let items) = await iterator.next() { return items }
        return []
    }

    private static func mail(_ action: String, _ source: MemorySource) async {
        let all = await items(source, in: .main)
        guard var item = all.first(where: { $0.id == "maya" }), case .message(var message) = item.content,
              var draft = message.live.first,
              case let .mail(to, address, subject, paragraphs, attachment) = draft.preview else { return }
        switch action {
        case "edit", "shorter":
            let words: [String]
            if action == "edit" {
                let editor = NSTextView(frame: NSRect(x: 0, y: 0, width: 360, height: 130))
                editor.isRichText = false
                editor.font = .systemFont(ofSize: 13)
                editor.string = paragraphs.joined(separator: "\n\n")
                let alert = NSAlert()
                alert.messageText = subject
                alert.informativeText = "To \(to), \(address)"
                alert.accessoryView = editor
                alert.addButton(withTitle: "Save")
                alert.addButton(withTitle: "Cancel")
                guard let window = NSApp.keyWindow,
                      await alert.beginSheetModal(for: window) == .alertFirstButtonReturn else { return }
                words = editor.string.components(separatedBy: "\n\n")
            } else {
                words = ["Hi Maya,", "October closed at 41 clinics, up from 36. Net revenue retention held at 104%.", "Best, Lena"]
            }
            draft.preview = .mail(to: to, address: address, subject: subject, paragraphs: words, attachment: attachment)
            message.live = [draft]
        case "send", "later":
            message.text = action == "send" ? "Sent to \(to)." : "I kept the draft for later."
            message.live = []
            message.attachments = []
            item.offers = []
            try? await source.setTaskStatus("maya", status: action == "send" ? "done" : "todo")
            if var answers = all.first(where: { $0.id == "maya-answers" }), case .question(var question) = answers.content {
                question.answer = Choice.ID(action)
                answers.content = .question(question)
                source.change(answers)
            }
        default:
            return
        }
        item.content = .message(message)
        source.change(item)
    }

    private static func change(_ action: String, _ source: MemorySource) async {
        let chat = Chat.subAgent("usage-drop")
        guard var item = await items(source, in: chat).first(where: { $0.id == "run-tests" }),
              case .message(var message) = item.content, var pull = message.live.first,
              case let .change(branch, added, removed, files, tests, _) = pull.preview else { return }
        if action == "merge" || action == "stop" {
            if action == "merge" {
                pull.preview = .change(branch: branch, added: added, removed: removed, files: files, testsPassed: tests, state: "Merged")
                message.live = [pull]
                item.offers = []
            }
            message.turn = nil
            item.content = .message(message)
            source.change(item, in: chat)
            if action == "stop" { try? await source.stop("usage-drop") }
        } else if let window = NSApp.keyWindow {
            let alert = NSAlert()
            alert.messageText = action == "open-pr" ? "Pull request 482" : pull.title
            alert.informativeText = [pull.title, branch, "+\(added) −\(removed) in \(files) files", "\(tests) tests passed"].joined(separator: "\n")
            await alert.beginSheetModal(for: window)
        }
    }
}
#endif
