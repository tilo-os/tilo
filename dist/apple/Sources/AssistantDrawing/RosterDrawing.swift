import AssistantCore
import Foundation

/// The three moments in the Roster drawing. Only the picture and demo target uses this source.
public enum RosterDrawing: String, CaseIterable, Sendable {
    case main, board, usage

    public var windowID: String {
        switch self {
        case .main: "w1"
        case .board: "w2"
        case .usage: "w3"
        }
    }

    public var now: Date { Drawing.at(9, self == .board ? 55 : 51) }

    public var content: MemorySource.Content {
        let person = Person(id: "lena", name: "Lena Brandt", workspace: "Personal")
        var content = MemorySource.Content()
        content.session = .signedIn(person)
        content.pairsAs = person
        content.main = self == .board ? boardChat : mainChat
        content.subAgents = [
            SubAgent(id: "usage-drop", title: "Usage drop: investigate", role: "Coder",
                     runsOn: "Claude Code on the cloud machine", location: .server, started: Drawing.at(9, 20)),
            SubAgent(id: "board-deck", title: "Find the Q3 board deck", role: "Researcher", state: .needsYou, started: Drawing.at(9, 31)),
            SubAgent(id: "pricing", title: "Competitor pricing watch", role: "Researcher", started: Drawing.at(9, 20)),
            SubAgent(id: "data-room", title: "Data room: open requests", role: "Researcher", state: .done,
                     started: Drawing.at(15, 10, day: 16), finished: Drawing.at(16, 2, day: 16)),
        ]
        content.subAgentChats = [
            "usage-drop": investigation,
            "board-deck": [Item(id: "two-versions", at: Drawing.at(9, 31), .message(Message(.assistant, "Two versions exist. Which one?")))],
            "pricing": [Item(id: "three-pages", at: Drawing.at(9, 20), .message(Message(.assistant, "Reading three pricing pages.")))],
            "data-room": [Item(id: "none-open", at: Drawing.at(16, 2, day: 16), .message(Message(.assistant, "Four requests answered, none open.")))],
        ]
        content.tasks = [
            AssistantTask(id: "maya", title: "Reply to Maya at Northlight", state: .readyForReview, isImportant: true, item: "maya"),
            AssistantTask(id: "deck-draft", title: "Board deck for Friday: first draft", state: .readyForReview),
            AssistantTask(id: "deck", title: "Find the Q3 board deck", state: .needsInput, note: "Two versions exist. Which one?"),
            AssistantTask(id: "usage", title: "Find out why usage dropped", state: .inProgress, note: "4 of 6 steps"),
            AssistantTask(id: "pricing", title: "Compare competitor pricing", state: .inProgress, note: "2 of 5 steps"),
        ]
        if self == .board {
            content.subAgents.insert(SubAgent(id: "board-writer", title: "Board update: draft", role: "Writer", started: Drawing.at(9, 52), live: Self.document), at: 0)
            content.subAgentChats["board-writer"] = [
                Item(id: "section-two", at: now, .message(Message(.assistant, "Writing section 2 of 4."))),
            ]
            content.tasks.append(AssistantTask(id: "board-update", title: "Board update for Friday", state: .inProgress, item: "board-update", workingSince: Drawing.at(9, 52)))
        }
        content.replies = ["maya": [
            Item(id: "maya-figures", at: Drawing.at(9, 12), .message(Message(.assistant, "October closed at 41 clinics, up from 36. Net revenue retention held at 104%."))),
            Item(id: "maya-sheet", at: Drawing.at(9, 12), .message(Message(.assistant, "The full sheet is attached."))),
        ]]
        content.automations = [
            Automation(id: "remind-jonas", sort: .scheduled, title: "Remind: call Jonas", summary: "today 10:14", next: Drawing.at(10, 14), once: true),
            Automation(id: "morning-rundown", sort: .scheduled, title: "Morning rundown", summary: "every day", next: Drawing.at(7, 30, day: 18)),
        ]
        content.supervision = Supervision(model: "Claude Opus 5.5", workspaces: ["Personal"])
        return content
    }

    private var mainChat: [Item] {
        let morning = TaskLine(task: "morning-rundown", title: "Morning rundown", state: .scheduled("every day"))
        let inbound = TaskLine(task: "investor-inbound", title: "Answer investor inbound", state: .actedAlone)
        let maya = TaskLine(task: "maya", title: "Reply to Maya at Northlight", state: .replies(2))
        let metrics = Attachment(id: "october-metrics", name: "October metrics.sheet", type: "public.spreadsheet")
        let mail = LiveThing(id: "mail-draft", title: "October numbers", reference: "demo:maya-mail", preview: .mail(
            to: "Maya Okonkwo", address: "maya@northlight.example", subject: "October numbers", paragraphs: [
                "Hi Maya,", "October closed at 41 clinics, up from 36. Net revenue retention held at 104%. The full sheet is attached.", "Best, Lena",
            ], attachment: metrics.name))
        var scheduled = Item(id: "remind-scheduled", at: Drawing.at(9, 44), .report("Scheduled"))
        scheduled.activity = .scheduled(title: "Remind: call Jonas", detail: "today 10:14")
        return [
            Item(id: "rundown-1", at: Drawing.at(7, 30), .message(Message(.assistant, """
                Good morning. Today:
                - **10:30** Northlight, with a rundown on the fund 15 minutes before.
                - **14:00** Alder Clinic Group, moved from Wednesday.
                - **Open:** two things wait for your yes.
                """)), task: morning),
            Item(id: "rundown-2", at: Drawing.at(7, 30), .message(Message(.assistant, "Nine mails sorted since seven. None of them needs you.")), task: morning),
            Item(id: "dima", at: Drawing.at(9, 12), .report("Dima at Juniper reached out. I responded in the usual way."), task: inbound),
            Item(id: "maya", at: Drawing.at(9, 12), .message(Message(.assistant,
                "Maya, who led your seed, asks for the October numbers. I drafted a reply with the figures from the metrics sheet.",
                attachments: [metrics], live: [mail])), task: maya, isImportant: true,
                 offers: [Offer(id: "later", title: "Not now"), Offer(id: "edit", title: "Edit"), Offer(id: "send", title: "Send", isMain: true)]),
            Item(id: "maya-answers", at: Drawing.at(9, 12), .question(Question(id: "maya-answers", text: "", choices: [
                Choice(id: "send", title: "Send it"), Choice(id: "shorter", title: "Make it shorter"), Choice(id: "later", title: "Not now"),
            ]))),
            Item(id: "remind-ask", at: Drawing.at(9, 44), .message(Message(.person, "remind me in 30 minutes to call Jonas"))),
            Item(id: "remind-answer", at: Drawing.at(9, 44), .message(Message(.assistant, "I will remind you at 10:14."))),
            scheduled,
        ]
    }

    public static let document = LiveThing(id: "november-board-update", title: "Board update, November", reference: "demo:board-update", preview: .writer(
        app: "Writer",
        people: [WriterPeer(name: "Writer", initials: "", isPerson: false), WriterPeer(name: "Lena", initials: "LB", isPerson: true)],
        blocks: [
            WriterBlock(heading: "1. Summary", text: "October closed at 41 clinics on Harbor, up from 36. Net revenue retention held at 104%. Two pilots converted, and one clinic group paused.", caret: "Lena"),
            WriterBlock(heading: "2. Growth", text: "New bookings came mostly from referrals: seven of the nine new clinics named an existing customer ", fresh: "as the reason they", caret: "Writer"),
        ]))

    private var boardChat: [Item] {
        let at = Drawing.at(9, 52)
        let task = TaskLine(task: "board-update", title: "Board update for Friday")
        var started = Item(id: "writer-started", at: at, .report("Started a sub-agent"))
        started.activity = .started(id: "board-writer")
        return [
            Item(id: "ask-board", at: at, .message(Message(.person, "Draft the board update for Friday. Use the October numbers and last month's update as the pattern."))),
            Item(id: "on-it", at: at, .message(Message(.assistant, "On it. A writer has the draft, and I am pulling the numbers."))),
            started,
            Item(id: "board-update", at: at, .message(Message(.assistant, "", live: [Self.document])), task: task),
            Item(id: "writer-question", at: at, .question(Question(id: "writer-question", text: "Last month you led with revenue. This month churn moved more. Which goes first?", choices: [
                Choice(id: "revenue", title: "Revenue first, as last month"), Choice(id: "churn", title: "Churn first"),
                Choice(id: "decide", title: "You decide, and tell me why"),
            ]))),
            Item(id: "protected", at: at, .secret(SecretRequest(id: "metrics", text: "The metrics dashboard asks for a sign-in. Type the password below. I can use it to sign in, and I cannot read it.", name: "metrics.harbor.example", manager: "Bitwarden"))),
            Item(id: "pulling-metrics", at: now, .message(Message(.assistant, "", turn: .init(now: .step("Pulling October numbers from the metrics sheet"), began: now)))),
        ]
    }

    private var investigation: [Item] {
        var result = Array(Drawing.usageDropChat.prefix(4))
        let at = Drawing.at(9, 38)
        let change = LiveThing(id: "safari-session", title: "Fix: keep the session on Safari", chat: .subAgent("usage-drop"), reference: "demo:safari-session",
                               preview: .change(branch: "fix/safari-session", added: 38, removed: 6, files: 3, testsPassed: 212, state: "Ready for review"))
        result.append(Item(id: "safari-ask", at: at, .message(Message(.person, "is it only Safari?"))))
        result.append(Item(id: "run-tests", at: at, .message(Message(.assistant,
            "Yes. 96% of the lost sessions are Safari. A fix is on a branch, with a test that fails without it.",
            live: [change], turn: .init(now: .step("Running the full tests on build 4813"), began: now.addingTimeInterval(-120)))),
            notice: "Comparing event counts per build.",
            offers: [Offer(id: "open-pr", title: "Open the pull request", isMain: true), Offer(id: "show-change", title: "Show the change")]))
        result.append(Item(id: "safari-answers", at: at, .question(Question(id: "safari-answers", text: "", choices: [
            Choice(id: "merge", title: "Merge it"), Choice(id: "show-change", title: "Show the change"), Choice(id: "stop", title: "Stop"),
        ]))))
        return result
    }
}
