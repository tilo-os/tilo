import Foundation

// What the assistant's window shows, as plain values. Nothing here knows where the values come
// from: `AssistantSource` hands them over, and the views draw them.

/// The main chat, a separate thread in it, or a sub-agent's conversation.
public enum Chat: Hashable, Sendable {
    case main
    case subAgent(SubAgent.ID)
    case thread(AssistantThread.ID)

    public var routeName: String {
        switch self {
        case .main: "main"
        case .subAgent(let id): "sub-agent:\(id.value)"
        case .thread(let id): "thread:\(id.value)"
        }
    }
}

/// A conversation owned by the person's direct chat with their assistant.
/// The identifier is assigned by the workspace, never by a draft or window.
public struct AssistantThread: Identifiable, Hashable, Sendable {
    public typealias ID = Identifier<AssistantThread>
    public let id: ID
    public var title: String

    public init(id: ID, title: String) {
        self.id = id
        self.title = title
    }
}

/// Whose assistant this is.
public struct Person: Identifiable, Hashable, Sendable {
    public typealias ID = Identifier<Person>
    public var id: ID
    public var name: String
    /// The workspace the assistant lives in, as the sidebar's foot names it.
    public var workspace: String
    /// The stable workspace identity, once this device has rejoined it.
    public var workspaceID: String?

    public init(id: ID, name: String, workspace: String, workspaceID: String? = nil) {
        self.id = id
        self.name = name
        self.workspace = workspace
        self.workspaceID = workspaceID
    }

    /// During restoration the account is known before the workspace name arrives.
    public func continuesSession(with next: Person?) -> Bool {
        guard let next, id == next.id else { return false }
        if let workspaceID, let nextID = next.workspaceID { return workspaceID == nextID }
        return workspace.isEmpty || next.workspace.isEmpty || workspace == next.workspace
    }

    /// The letters in their picture: the first of the first and of the last word.
    public var initials: String {
        let words = name.split(whereSeparator: \.isWhitespace)
        let letters = [words.first, words.count > 1 ? words.last : nil].compactMap { $0?.first }
        return String(letters).uppercased()
    }
}

/// Where this device stands with the person's Tilo.
public enum Session: Equatable, Sendable {
    /// Nobody is signed in on this device. The window shows the way in.
    case signedOut
    /// Nobody is signed in on this device any more: the workspace it was let into is no longer
    /// on its site, which was set up again since, or the workspace was deleted. The window
    /// shows the way in and says so, until the device is paired again.
    case reset
    /// A link was taken, and Tilo asks before anything else: whose devices this one would join
    /// and which server adds it. The window shows what Tilo says and goes on only when the
    /// person presses.
    case asked(PairingAsk)
    /// A link was taken, and a device where the person is signed in has yet to say yes.
    case pairing
    /// A device where the person is signed in asks whether it shows this code. The window shows
    /// it, so the person compares the two before they approve there.
    case confirming(code: String)
    case signedIn(Person)
}

/// What Tilo asks a person before a device is paired with a link, in Tilo's own sentences and
/// with its own words for the two ways on. A link is written by whoever made it, so the person
/// reads whose devices this one would join, and on which server, before anyone is asked.
public struct PairingAsk: Equatable, Sendable {
    public var heading: String
    /// Whose device this becomes, which server adds it, and what follows from that.
    public var said: [String]
    /// What going on is called, and what stopping is called.
    public var go: String
    public var stop: String
    /// The site this app pairs with, its address in full. The card says it under Tilo's own
    /// sentences, whoever handed the link. Empty where nothing knows it.
    public var site: String

    public init(heading: String, said: [String], go: String, stop: String, site: String = "") {
        self.heading = heading
        self.said = said
        self.go = go
        self.stop = stop
        self.site = site
    }
}

/// What stands between the person and their assistant's first answer, in the order it is
/// settled: the assistant itself, then a provider of their own, then a model of it.
public enum Setup: Equatable, Sendable {
    /// Not known yet, or nothing to say of it: the main chat shows nothing.
    case unknown
    /// The person's assistant is being looked for, as at every start, and what answers for it
    /// is being read. Nothing is said of it but that the app waits for Tilo: the window's one
    /// sentence from its opening until the main chat stands.
    case findingAssistant
    /// As `findingAssistant`, where their server has been making their own workspace for a
    /// while: the first time it is asked for, that can take minutes, and the main chat says so.
    /// Only the start of a device that keeps no person yet says it: a later start makes nothing.
    case makingWorkspace
    /// The person keeps no assistant, and one is being made for them: the first time. Only
    /// then does the main chat say that their assistant is being set up.
    case makingAssistant
    /// It could not be found or made. The sentence says why, in Tilo's own words where it has any.
    case noAssistant(String)
    /// The owner's primary still exists. Checking its status must never create a new agent.
    public enum Stop: Equatable, Sendable { case paused, offHost }
    case assistantStopped(Stop)
    /// No provider is linked. These can be, each with a key of the person's own.
    case needsProvider([ProviderChoice])
    /// A provider is linked and no model answers in the main chat yet. These are offered.
    case needsModel([ModelChoice])
    case ready
}

/// A model provider the person can link with a key of their own.
public struct ProviderChoice: Identifiable, Equatable, Sendable {
    public typealias ID = Identifier<ProviderChoice>
    public var id: ID
    public var name: String
    /// Whether the person's vault keeps a key for it already: it is linked, and a key typed
    /// for it takes that key's place.
    public var isLinked: Bool
    /// Server-supplied direct page where the person can create or manage an API key for this
    /// provider. Nil when the server provides no link.
    public var keyURL: URL?

    public init(id: ID, name: String, isLinked: Bool = false, keyURL: URL? = nil) {
        self.id = id
        self.name = name
        self.isLinked = isLinked
        self.keyURL = keyURL
    }
}

/// Whether the person's Tilo answers right now, as far as anything has shown it.
public enum Reach: Equatable, Sendable {
    /// Not known yet: nothing was tried, or the first try has not ended. Nothing is said to
    /// have failed, however long the try takes.
    case unknown
    case reachable
    /// A try has ended without getting in.
    case unreachable
}

// MARK: - The conversation

/// One piece of a conversation.
public struct Item: Identifiable, Equatable, Sendable {
    public typealias ID = Identifier<Item>
    public var id: ID
    public var at: Date
    public var content: Content
    /// An event reported in the conversation, with a link to the object it describes.
    public var activity: Activity?
    public enum Activity: Codable, Equatable, Sendable {
        case scheduled(title: String, detail: String)
        case started(id: SubAgent.ID)
    }
    /// The task this belongs to. Pieces that follow one another under the same task stand under
    /// one line that names it: the task's line with its replies.
    public var task: TaskLine?
    /// The assistant judged this important for the person's day: it carries the mark.
    public var isImportant: Bool
    /// Why this did not interrupt the person, in the assistant's own sentence. Nil when it did
    /// interrupt, or when there is nothing to say about it.
    public var keptQuiet: String?
    /// What a notification says of this piece, in the assistant's words, where that is shorter
    /// than the piece. Nil: the piece's own words.
    public var notice: String?
    /// What the person can do about this piece with one press where they are told of it, as
    /// their Tilo offers it there. Empty: the piece's own first answer, where it asks something.
    public var offers: [Offer]
    /// How often the person's Tilo told them of this again because it insists. A piece whose
    /// count went up is told once more.
    public var raised: Int
    /// The name a push gives this piece on this device, where the person's Tilo told them of it
    /// and the device may be told while the app is closed. The system keeps the piece's notice
    /// under it, so a push for the same piece takes that notice's place.
    public var toldAs: String?
    /// Their Tilo held remote push for this piece during quiet or focus hours, so even an open
    /// app lists its notice passively without sound or lighting the screen.
    public var pushHeld: Bool

    public init(id: ID, at: Date, _ content: Content, task: TaskLine? = nil, isImportant: Bool = false,
                keptQuiet: String? = nil, notice: String? = nil, offers: [Offer] = [], raised: Int = 0,
                pushHeld: Bool = false) {
        self.id = id
        self.at = at
        self.content = content
        self.task = task
        self.isImportant = isImportant
        self.keptQuiet = keptQuiet
        self.notice = notice
        self.offers = offers
        self.raised = raised
        self.pushHeld = pushHeld
    }

    public enum Content: Equatable, Sendable {
        /// Words from the person, the assistant, or the main agent to a sub-agent.
        case message(Message)
        /// One line after the assistant acted alone: who reached out, and that it answered.
        case report(String)
        /// Something the assistant asks, with the answers as buttons.
        case question(Question)
        /// A secret it needs: a protected field that is no part of the conversation.
        case secret(SecretRequest)
        /// A service the person named by its address, which wants a sign-in.
        case connection(ConnectionOffer)
        /// Something the assistant set up to happen by itself, shown for review.
        case event(EventCard)
        /// What the person should know before something begins.
        case brief(Brief)
        /// A reminder the person asked for, when its time has come.
        case reminder(String)
    }
}

/// The line that names a task above the pieces that belong to it.
public struct TaskLine: Equatable, Sendable {
    public var task: AssistantTask.ID
    public var title: String
    public var state: State

    public init(task: AssistantTask.ID, title: String, state: State = .none) {
        self.task = task
        self.title = title
        self.state = state
    }

    /// What the line says after the task's name.
    public enum State: Equatable, Sendable {
        case none
        /// It came at its time. The words say how often, as the source says it: "every day".
        case scheduled(String)
        /// The assistant acted alone, on a lasting instruction.
        case actedAlone
        /// The task has this many replies, more than stand here.
        case replies(Int)
    }
}

/// What a message answers: one piece of its conversation, whole or a part of its words.
public struct Answered: Equatable, Sendable {
    /// The piece that is answered.
    public var piece: Item.ID
    /// Its words as the piece holds them, or the part of them that is answered. Empty where this
    /// device does not hold the piece.
    public var words: String
    /// Whether `words` are a part of the piece that was marked, and not the piece whole.
    public var isPart: Bool
    /// Where a marked part stands in the piece's own words, in UTF-8 bytes. Nil for a piece
    /// answered whole.
    public var span: Range<Int>?

    public init(_ piece: Item.ID, words: String, isPart: Bool = false, span: Range<Int>? = nil) {
        self.piece = piece
        self.words = words
        self.isPart = isPart
        self.span = span
    }

    /// Where a marked part stands in the words it was marked in, in UTF-8 bytes: the stretch that
    /// holds it. A part is marked in the plain words, so where Markdown's own signs stand between
    /// its words the stretch reaches from its first word to its last, and where even those are not
    /// found it is the words whole.
    public static func span(of part: String, in words: String) -> Range<Int> {
        func bytes(_ range: Range<String.Index>) -> Range<Int> {
            words.utf8.distance(from: words.startIndex, to: range.lowerBound)..<words.utf8.distance(from: words.startIndex, to: range.upperBound)
        }
        let whole = 0..<words.utf8.count
        if let exact = words.range(of: part) { return bytes(exact) }
        // The round sign a bubble draws for a list's dash is not in the words.
        let tokens = part.split(whereSeparator: \.isWhitespace).map(String.init).filter { $0 != "•" }
        var from = words.startIndex
        var first: String.Index?
        var last = words.startIndex
        for token in tokens {
            guard let found = words.range(of: token, range: from..<words.endIndex) else { return whole }
            if first == nil { first = found.lowerBound }
            last = found.upperBound
            from = found.upperBound
        }
        guard let first, first < last else { return whole }
        return bytes(first..<last)
    }

    /// The words as one line of plain text: what stands above the field and above a reply.
    public var line: String {
        Markdown.copied(words).split(whereSeparator: \.isNewline)
            .map { $0.trimmingCharacters(in: .whitespaces) }.filter { !$0.isEmpty }.joined(separator: " ")
    }

    /// Format this answered/quoted passage above `text` as a Markdown blockquote fallback when
    /// Chat does not keep a separate structured `answers` link.
    public func markdownQuoted(above text: String) -> String {
        let lines = Markdown.copied(words).split(whereSeparator: \.isNewline)
            .map { $0.trimmingCharacters(in: .whitespaces) }.filter { !$0.isEmpty }
        let quoted = isPart ? lines : Array(lines.prefix(1))
        guard !quoted.isEmpty else { return text }
        return quoted.map { "> \($0)" }.joined(separator: "\n") + "\n\n" + text
    }
}

public struct Message: Equatable, Sendable {
    public var author: Author
    /// Markdown.
    public var text: String
    public var attachments: [Attachment]
    /// The plain-text reference the person chose to send with a window capture.
    public private(set) var windowReference: String?
    /// Live Tilo things that stand in this message. The views leave room for each and draw none.
    public var live: [LiveThing]
    /// Why the model gave no answer here, where the person's server says so with the reply and
    /// the cause is one the person mends themselves: the key, the key's account, or no provider.
    /// Nil for every other message, and for a failure whose cause their server does not say.
    public var keyFault: KeyFault?
    /// What the turn that writes this reply does, where the person's Tilo says so with the
    /// reply. Nil for a reply no turn works on, and for every other message.
    public var turn: Turn?
    /// The message of its conversation this one answers, where it answers one.
    public var answers: Answered?

    public init(_ author: Author, _ text: String, attachments: [Attachment] = [], live: [LiveThing] = [],
                keyFault: KeyFault? = nil, turn: Turn? = nil, answers: Answered? = nil) {
        self.author = author
        (self.text, self.windowReference) = author == .person
            ? WindowContext.separate(text, attachments: attachments) : (text, nil)
        self.attachments = attachments
        self.live = live
        self.keyFault = keyFault
        self.turn = turn
        self.answers = answers
    }

    public enum Author: Equatable, Sendable {
        case person
        /// Whoever this conversation is with: the assistant in the main chat, the sub-agent in its own.
        case assistant
        /// The main agent, writing to a sub-agent: the job it gave, or an instruction while it works.
        case mainAgent(MainAgentWord)
    }

    public enum MainAgentWord: Equatable, Sendable {
        case job
        case instruction
    }

    /// What a turn does while it writes a reply: what it does now, since when, and the steps
    /// it has taken. The words of a step are the system's own, never the app's.
    public struct Turn: Equatable, Sendable {
        public var now: Now
        /// When it took the message up.
        public var began: Date
        /// The steps it has taken so far, oldest first.
        public var steps: [Step]

        public init(now: Now, began: Date, steps: [Step] = []) {
            self.now = now
            self.began = began
            self.steps = steps
        }

        public enum Now: Equatable, Sendable {
            /// Its model thinks. The newest words it gave of its thinking; empty where it gave none.
            case thinking(String)
            /// It takes a step, in the step's own words as the person's Tilo says them; nil
            /// where their Tilo says only a tool's bare name.
            case step(String?)
            /// It writes the reply's words.
            case writing
        }

        /// One step of a turn, as one line says it.
        public struct Step: Identifiable, Equatable, Sendable {
            public var id: String
            /// The step in the system's own words: the action's label, and what it is about.
            public var words: String
            /// How long it took, where the device saw it begin and end.
            public var took: TimeInterval?
            public var outcome: Outcome

            public init(id: String, words: String, took: TimeInterval? = nil, outcome: Outcome = .done) {
                self.id = id
                self.words = words
                self.took = took
                self.outcome = outcome
            }

            public enum Outcome: Equatable, Sendable {
                /// It was begun and has not ended.
                case going
                case done
                /// It was refused or failed.
                case failed
            }
        }
    }

    /// A cause of a reply without an answer that another key or another provider mends.
    public enum KeyFault: Equatable, Sendable {
        /// The provider refused the key, or the key's account: the provider by the id and the
        /// name the person's server gives it.
        case key(ProviderChoice.ID, name: String)
        /// No provider of the person's was there to ask.
        case noProvider
    }
}

extension Message {
    /// Whether nothing of it is drawn: no words, nothing attached, no live thing, and no way back
    /// to a key under it. A turn leaves such a reply when what its person wrote next takes the
    /// turn along: the answer stands under their newest words.
    public var showsNothing: Bool {
        text.allSatisfy(\.isWhitespace) && attachments.isEmpty && live.isEmpty && keyFault == nil
    }
}

extension Item {
    /// Whether a conversation draws nothing for it: a message that shows nothing.
    public var showsNothing: Bool {
        if case .message(let message) = content { message.showsNothing } else { false }
    }
}

/// A file that came with a message.
public struct Attachment: Identifiable, Equatable, Sendable {
    public typealias ID = Identifier<Attachment>
    public var id: ID
    public var name: String
    /// The system's name for the kind of file, such as `public.png`.
    public var type: String
    public var bytes: Int?

    public init(id: ID, name: String, type: String, bytes: Int? = nil) {
        self.id = id
        self.name = name
        self.type = type
        self.bytes = bytes
    }
}

/// A live Tilo thing: an app on a record, or a written view on live records. What it is and how
/// it is drawn is the source's own business. The frame only leaves room for it and hands this
/// value to the view the source supplies.
public struct LiveThing: Identifiable, Hashable, Sendable {
    public typealias ID = Identifier<LiveThing>
    public var id: ID
    /// What it is called, for people and for VoiceOver.
    public var title: String
    /// The conversation it stands in: the one whose window shows it.
    public var chat: Chat
    /// Whatever the source needs to find it again. Nothing but the source's own view reads it.
    public var reference: String
    /// Whether the source's view says how tall the thing is, as a view on live data does. One that
    /// does not keeps the shape its source's view gives it.
    public var sizesItself: Bool
    /// Whether it is the person's to end here: a thing their own assistant shared for them. The
    /// source says so from what Tilo keeps of the share. Tilo decides when they ask.
    public var theirsToEnd: Bool
    /// A resource projection supplied by the source when it can present the record inline.
    public var preview: LiveCardPreview?
    /// The app named by the shared resource.
    public var appName: String?

    public init(id: ID, title: String, chat: Chat = .main, reference: String,
                sizesItself: Bool = false, theirsToEnd: Bool = false, preview: LiveCardPreview? = nil, appName: String? = nil) {
        self.id = id
        self.title = title
        self.chat = chat
        self.reference = reference
        self.sizesItself = sizesItself
        self.theirsToEnd = theirsToEnd
        self.preview = preview
        self.appName = appName
    }

    /// Canonical identity for deduplicating stage tabs and live mounts per underlying resource
    /// (falling back to the card's own id when no reference is present).
    public var mountKey: String { reference.isEmpty ? id.value : reference }

    /// Normalizes a live document or window title published by a mounted app: replaces newlines and
    /// control characters with blanks, collapses whitespace runs, and caps length at 120 characters.
    public static func sanitizedTitle(_ raw: String) -> String {
        let stripped = raw.unicodeScalars.map { scalar -> Character in
            (CharacterSet.newlines.contains(scalar) || CharacterSet.controlCharacters.contains(scalar))
                ? " "
                : Character(scalar)
        }
        let collapsed = String(stripped)
            .split(whereSeparator: \.isWhitespace)
            .joined(separator: " ")
        return String(collapsed.prefix(120)).trimmingCharacters(in: .whitespacesAndNewlines)
    }
}

/// An answer the person can give with one press.
public struct Choice: Identifiable, Equatable, Sendable {
    public typealias ID = Identifier<Choice>
    public var id: ID
    /// What happens, in the assistant's words: "Send it".
    public var title: String
    /// The answer the assistant expects first.
    public var isMain: Bool

    public init(id: ID, title: String, isMain: Bool = false) {
        self.id = id
        self.title = title
        self.isMain = isMain
    }
}

/// Something the person can do about a piece with one press where they are told of it: a
/// button under its notification. Their Tilo says what it does; the frame shows it and hands
/// the press back.
public struct Offer: Identifiable, Equatable, Sendable {
    public typealias ID = Identifier<Offer>
    public var id: ID
    /// What happens, in the words of whoever offers it: "Send it".
    public var title: String
    /// The one expected first.
    public var isMain: Bool
    /// The agent that offered it, by name. Nil for what Tilo offers itself.
    public var by: String?

    public init(id: ID, title: String, isMain: Bool = false, by: String? = nil) {
        self.id = id
        self.title = title
        self.isMain = isMain
        self.by = by
    }
}

/// What the person was told while no device of theirs was looking, as their Tilo counts it at
/// their first look after: one message at the top of the new stretch of the main chat.
public struct SinceLeft: Equatable, Sendable {
    /// When the person left.
    public var left: Date
    /// What still waits for them: a question not answered, a thing that insists and was not seen.
    public var waits: [Line]
    /// What the assistant did without asking, because something of theirs came.
    public var didAlone: [Line]
    /// Everything else they were told meanwhile.
    public var cameIn: [Line]

    public init(left: Date, waits: [Line] = [], didAlone: [Line] = [], cameIn: [Line] = []) {
        self.left = left
        self.waits = waits
        self.didAlone = didAlone
        self.cameIn = cameIn
    }

    /// Nothing happened meanwhile: the conversation says nothing of the absence.
    public var isEmpty: Bool { waits.isEmpty && didAlone.isEmpty && cameIn.isEmpty }

    /// The lines in `waits` that still wait for the person.
    public var waiting: [Line] { waits.filter { $0.state == .waiting } }

    public struct Line: Identifiable, Equatable, Sendable {
        public enum State: Equatable, Hashable, Sendable {
            case waiting
            case done
            case takenBack
        }

        public var id: String
        /// Plain words, as the person was told them.
        public var words: String
        /// The piece of the main chat it is about, where that piece is held.
        public var item: Item.ID?
        public var isImportant: Bool
        public var state: State = .waiting

        public init(id: String, words: String, item: Item.ID? = nil, isImportant: Bool = false, state: State = .waiting) {
            self.id = id
            self.words = words
            self.item = item
            self.isImportant = isImportant
            self.state = state
        }
    }
}

public struct Question: Identifiable, Equatable, Sendable {
    public typealias ID = Identifier<Question>
    public var id: ID
    /// Markdown.
    public var text: String
    public var choices: [Choice]
    /// The choice the person made. Nil while the question waits.
    public var answer: Choice.ID?

    public init(id: ID, text: String, choices: [Choice], answer: Choice.ID? = nil) {
        self.id = id
        self.text = text
        self.choices = choices
        self.answer = answer
    }

    public var waits: Bool { answer == nil }
}

/// A secret the assistant needs. It uses the secret and never reads it: what the person types
/// goes to `AssistantSource.keep(_:for:)` and nowhere else.
public struct SecretRequest: Identifiable, Equatable, Sendable {
    public typealias ID = Identifier<SecretRequest>
    public var id: ID
    /// Markdown.
    public var text: String
    /// What the secret is for: the name of a site or a service.
    public var name: String
    /// The person's password manager by name, when one is connected.
    public var manager: String?
    public var state: State

    public init(id: ID, text: String, name: String, manager: String? = nil, state: State = .waiting) {
        self.id = id
        self.text = text
        self.name = name
        self.manager = manager
        self.state = state
    }

    public enum State: Equatable, Sendable {
        case waiting
        /// The vault has it now.
        case kept
        /// The person did not give it.
        case declined
        /// It was typed and kept, and where it belongs did not take it: what their server said of
        /// that, in its words.
        case refused(String)
    }
}

public struct ConnectionOffer: Identifiable, Equatable, Sendable {
    public typealias ID = Identifier<ConnectionOffer>
    public var id: ID
    /// Markdown.
    public var text: String
    /// The service's name.
    public var name: String
    /// How many commands it offers, when it says so before anyone signed in.
    public var commands: Int?
    /// Whether the service wants the person to sign in before it is used.
    public var needsSignIn: Bool
    /// The site that sign-in happens at, by name, when the service names it.
    public var signInAt: String?
    public var state: State

    public init(id: ID, text: String, name: String, commands: Int? = nil, needsSignIn: Bool = true, signInAt: String? = nil,
                state: State = .waiting) {
        self.id = id
        self.text = text
        self.name = name
        self.commands = commands
        self.needsSignIn = needsSignIn
        self.signInAt = signInAt
        self.state = state
    }

    public enum State: Equatable, Sendable {
        case waiting
        case connected
        case declined
    }
}

/// Something the assistant set up, shown in the conversation so the person can look at it and
/// change it by answering.
public struct EventCard: Equatable, Sendable {
    /// Markdown.
    public var text: String
    public var automation: Automation
    /// The answers, as a question the person may leave unanswered.
    public var question: Question.ID
    public var choices: [Choice]
    public var answer: Choice.ID?

    /// What the event keeps for its answers, once the person asked to see it: Markdown.
    public var shown: String?
    /// Where the card stands once something the person pressed was carried out.
    public var settled: Settled?

    public init(text: String, automation: Automation, question: Question.ID, choices: [Choice],
                answer: Choice.ID? = nil) {
        self.text = text
        self.automation = automation
        self.question = question
        self.choices = choices
        self.answer = answer
    }

    public enum Settled: Equatable, Sendable {
        /// Its person took back that it may act alone: it asks them each time.
        case asksEachTime
        /// Its person undid it: it is removed.
        case undone
    }
}

public struct Brief: Equatable, Sendable {
    /// The line above it, in the assistant's words: "Call in 15 minutes".
    public var title: String
    /// When what it prepares for begins, when that is known.
    public var begins: Date?
    /// Markdown.
    public var text: String

    /// Resources shared with the brief, in the order the assistant sent them.
    public var live: [LiveThing]
    public var attachments: [Attachment]

    public init(title: String, begins: Date? = nil, text: String, live: [LiveThing] = [], attachments: [Attachment] = []) {
        self.title = title
        self.begins = begins
        self.text = text
        self.live = live
        self.attachments = attachments
    }
}

// MARK: - Sub-agents

/// An agent the main agent started for one job. It is no task: the Tasks panel never lists it.
public struct SubAgent: Identifiable, Equatable, Sendable {
    public typealias ID = Identifier<SubAgent>
    public var id: ID
    /// The job in a few words: "Usage drop: investigate".
    public var title: String
    /// What the main agent made it: "Coder". Empty until it has chosen.
    public var role: String
    public var state: State
    /// What runs it and where: "Claude Code on the cloud machine".
    public var runsOn: String
    /// Structured classification of where this sub-agent works, populated from the server's
    /// agent record rather than scraped from localized prose. Nil only for legacy snapshots
    /// or fixtures that supply `runsOn` text alone.
    public var location: Location?
    public var started: Date
    public var startedBy: Starter
    /// When it finished, for one that is done.
    public var finished: Date?
    /// A live view of what it works on, when the source has one.
    public var live: LiveThing?
    /// The model explicitly selected for this agent and the working folder reported by its harness.
    public var modelName: String?
    public var folder: String?
    public var task: AssistantTask.ID?
    /// The agent's daily accounting and the coding harness's own cumulative spending.
    public var usageToday: Supervision.Usage?
    public var harnessSpentMicros: Int?
    public var produced: [Product] = []
    public var permissions: [Permission] = []

    /// An artifact the agent reported. Workspace addresses identify the exact item in a document.
    public struct Product: Identifiable, Equatable, Sendable {
        public let id, title, kind: String
        public let url: URL?
        public let app, document, resource: String?

        public init(id: String, title: String, kind: String, url: URL? = nil,
                    app: String? = nil, document: String? = nil, resource: String? = nil) {
            self.id = id
            self.title = title
            self.kind = kind
            self.url = url
            self.app = app
            self.document = document
            self.resource = resource
        }
    }

    /// A lasting allowance, in the words its permission record publishes for this agent.
    public struct Permission: Identifiable, Equatable, Sendable {
        public let id, action, on, place: String

        public init(id: String, action: String, on: String, place: String) {
            self.id = id
            self.action = action
            self.on = on
            self.place = place
        }
    }

    public init(id: ID, title: String, role: String = "", state: State = .working, runsOn: String = "",
                location: Location? = nil, started: Date, startedBy: Starter = .mainAgent,
                finished: Date? = nil, live: LiveThing? = nil) {
        self.id = id
        self.title = title
        self.role = role
        self.state = state
        self.runsOn = runsOn
        self.location = location
        self.started = started
        self.startedBy = startedBy
        self.finished = finished
        self.live = live
    }

    public enum State: Equatable, Sendable {
        case working
        case needsYou
        case done
        case failed
        case stopped
    }

    public enum Starter: Equatable, Codable, Sendable {
        case mainAgent
        case person
        case agent(name: String)
        case unspecified
    }

    /// Compact classification of where a sub-agent works.
    public enum Location: String, Equatable, Sendable {
        case server
        case macFolder
        case codingSandbox
    }
}

// MARK: - Tasks, scheduled things and events

/// A piece of work, however many sub-agents it takes.
public struct AssistantTask: Identifiable, Equatable, Sendable {
    public typealias ID = Identifier<AssistantTask>
    public var id: ID
    public var title: String
    public var state: State
    public var isImportant: Bool
    /// What it waits for, or one line about it: "Two versions exist. Which one?"
    public var note: String?
    /// Where it stands in the main chat, when it does.
    public var item: Item.ID?
    /// Tracker issue number (for example `#12`), when known.
    public var number: Int?
    /// When the assistant started an active background work session on this task, if running now.
    public var workingSince: Date?

    /// Direct child issues in tracker order, shown as the checklist of this task.
    public var steps: [Step]

    public struct Step: Equatable, Codable, Sendable {
        public enum State: String, Codable, Sendable { case done, working, waiting, pending }
        public var title: String
        public var state: State
        public var note: String?

        public init(_ title: String, _ state: State, note: String? = nil) {
            self.title = title
            self.state = state
            self.note = note
        }
    }

    /// Whether the assistant currently has an active work session running on this task.
    public var isActivelyWorking: Bool {
        workingSince != nil && state == .inProgress
    }

    public init(id: ID, title: String, state: State, isImportant: Bool = false, note: String? = nil,
                item: Item.ID? = nil, number: Int? = nil, workingSince: Date? = nil, steps: [Step] = []) {
        self.id = id
        self.title = title
        self.state = state
        self.isImportant = isImportant
        self.note = note
        self.item = item
        self.number = number
        self.steps = steps
        self.workingSince = workingSince
    }

    public enum State: Equatable, Sendable, CaseIterable {
        case readyForReview
        case needsInput
        case inProgress
        case upNext
        case resolved
    }
}

public struct TaskComment: Identifiable, Equatable, Sendable {
    public var id, author, body: String; public var at: Date?
    public init(id: String, author: String, body: String, at: Date? = nil) { self.id = id; self.author = author; self.body = body; self.at = at }
}

public struct TaskDetail: Equatable, Sendable {
    public var id: AssistantTask.ID; public var title, status, body: String; public var number: Int?
    public var state: AssistantTask.State; public var note: String?; public var workingSince: Date?; public var comments: [TaskComment]
    public init(id: AssistantTask.ID, title: String, number: Int? = nil, status: String = "", state: AssistantTask.State = .upNext,
                body: String = "", note: String? = nil, workingSince: Date? = nil, comments: [TaskComment] = []) {
        self.id = id; self.title = title; self.number = number; self.status = status; self.state = state
        self.body = body; self.note = note; self.workingSince = workingSince; self.comments = comments
    }
}

public struct ProposedTask: Identifiable, Equatable, Sendable {
    public typealias ID = Identifier<ProposedTask>
    public var id: ID; public var kind, title, why: String; public var issueID: String?; public var isEvent: Bool; public var proposedAt: Date
    public init(id: ID, kind: String, title: String, why: String, issueID: String? = nil, isEvent: Bool = false, proposedAt: Date = Date()) {
        self.id = id; self.kind = kind; self.title = title; self.why = why; self.issueID = issueID; self.isEvent = isEvent; self.proposedAt = proposedAt
    }
    public var trackerTaskID: String? { guard let issueID, !issueID.isEmpty else { return nil }; return issueID.split(separator: "/").last.map(String.init) ?? issueID }
}

/// Something the assistant does by itself: at a time, or when something else happens. Each was
/// set up by the assistant from what the person said, and is changed by telling it.
public struct Automation: Identifiable, Equatable, Sendable {
    public typealias ID = Identifier<Automation>
    public var id: ID
    public var sort: Sort
    /// "Morning rundown", "When a mail comes in".
    public var title: String
    /// One sentence under the title. For a scheduled thing when it comes ("Every day at 7:30."),
    /// for an event what the assistant does then.
    public var summary: String
    /// The next time it comes, for a scheduled thing.
    public var next: Date?
    /// Whether it comes once and is gone after.
    public var once: Bool
    /// What must hold for an event to count: "The sender is new".
    public var filter: String?
    /// How many times something must happen before the event counts.
    public var threshold: Int?
    /// What the assistant keeps with it: "your style, from 14 replies".
    public var note: String?
    /// Whether it acts without asking first.
    public var actsAlone: Bool
    /// Off is paused.
    public var isOn: Bool

    public init(id: ID, sort: Sort, title: String, summary: String, next: Date? = nil, once: Bool = false,
                filter: String? = nil, threshold: Int? = nil, note: String? = nil, actsAlone: Bool = false,
                isOn: Bool = true) {
        self.id = id
        self.sort = sort
        self.title = title
        self.summary = summary
        self.next = next
        self.once = once
        self.filter = filter
        self.threshold = threshold
        self.note = note
        self.actsAlone = actsAlone
        self.isOn = isOn
    }

    public enum Sort: Equatable, Sendable {
        /// Something at a time.
        case scheduled
        /// Something that happens when something else does.
        case event
    }
}

// MARK: - Supervision

public struct IMessageClaim: Equatable, Sendable, Identifiable {
    public var id: String { token }; public let token, phoneNumber: String; public let expiresAt: Date
    public init(token: String, phoneNumber: String, expiresAt: Date) { self.token = token; self.phoneNumber = phoneNumber; self.expiresAt = expiresAt }
}

/// What the assistant view shows: for looking, with a few switches.
public struct Supervision: Equatable, Sendable {
    public var isOn: Bool
    /// The model of the main chat. Nil while the person has linked no provider.
    public var model: String?
    public var usage: Usage
    public var connections: [Connection]
    public var logins: [Login]
    /// What the person's password manager holds for it: fetched when needed, never kept here.
    public var manager: ManagerLogins?
    /// What is important, in the person's own words, most general first.
    public var importance: [String]
    /// The situations those words depend on: "Travelling" is "no".
    public var situations: [Situation]
    /// What it has learned, newest first. `learnedCount` may be more than are listed.
    public var learned: [Learned]
    public var learnedCount: Int
    public var places: [Place]
    public var workspaces: [String]
    public var workspaceOptions: [WorkspaceOption]
    public var profiles: [Profile]
    public var activeProfile: Profile?
    public var mutedOffers: [String]
    public var destinationNote: String?
    public var day: PersonDay?
    public var iMessage: IMessage?

    public typealias CauseSpend = Usage.CauseSpend

    public init(isOn: Bool = true, model: String? = nil, usage: Usage = Usage(), connections: [Connection] = [],
                logins: [Login] = [], manager: ManagerLogins? = nil, importance: [String] = [],
                situations: [Situation] = [], learned: [Learned] = [], learnedCount: Int? = nil,
                places: [Place] = [], workspaces: [String] = [],
                workspaceOptions: [WorkspaceOption] = [], profiles: [Profile] = [], activeProfile: Profile? = nil,
                mutedOffers: [String] = [], destinationNote: String? = nil, day: PersonDay? = nil,
                iMessage: IMessage? = nil) {
        self.isOn = isOn; self.model = model; self.usage = usage; self.connections = connections
        self.logins = logins; self.manager = manager; self.importance = importance; self.situations = situations
        self.learned = learned; self.learnedCount = learnedCount ?? learned.count
        self.places = places; self.workspaces = workspaces; self.workspaceOptions = workspaceOptions
        self.profiles = profiles; self.activeProfile = activeProfile; self.mutedOffers = mutedOffers
        self.destinationNote = destinationNote; self.day = day; self.iMessage = iMessage
    }

    public struct IMessage: Equatable, Sendable {
        public struct Pending: Equatable, Sendable {
            public var code, smsURL, messageBody: String; public var expiresAt: Date
            public init(code: String, expiresAt: Date, smsURL: String, messageBody: String) { self.code = code; self.expiresAt = expiresAt; self.smsURL = smsURL; self.messageBody = messageBody }
        }
        public var available, optedOut: Bool; public var assistantNumber, connectedPhone, workspace: String?; public var pending: Pending?
        public init(available: Bool = false, assistantNumber: String? = nil, connectedPhone: String? = nil, workspace: String? = nil, optedOut: Bool = false, pending: Pending? = nil) {
            self.available = available; self.assistantNumber = assistantNumber; self.connectedPhone = connectedPhone; self.workspace = workspace; self.optedOut = optedOut; self.pending = pending
        }
        public var isConnected: Bool { !(connectedPhone?.trimmingCharacters(in: .whitespacesAndNewlines) ?? "").isEmpty }
    }

    public var trimmedDestinationNote: String? { let t = destinationNote?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""; return t.isEmpty ? nil : t }

    public struct Usage: Equatable, Sendable {
        public struct CauseSpend: Identifiable, Equatable, Sendable {
            public var id: String { kind }; public var kind: String; public var tokens, costCents: Int; public var isUnknownPrice: Bool
            public init(kind: String, tokens: Int = 0, costCents: Int = 0, isUnknownPrice: Bool = false) { self.kind = kind; self.tokens = tokens; self.costCents = costCents; self.isUnknownPrice = isUnknownPrice }
            public var label: String {
                switch kind.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
                case "turn", "main", "main_chat", "main-chat": AssistantWords.causeMainChat.said; case "event", "events": AssistantWords.causeEvents.said
                case "look", "look_round", "look-round": AssistantWords.causeLookRound.said; case "reflection", "reflections": AssistantWords.causeReflection.said
                case "shadow": AssistantWords.causeShadow.said; case "": AssistantWords.causeOther.said; default: kind.trimmingCharacters(in: .whitespacesAndNewlines)
                }
            }
            public func costText(currency: String) -> String {
                guard isUnknownPrice else { return Self.formatCents(costCents, currency: currency) }
                return costCents > 0 ? "\(Self.formatCents(costCents, currency: currency)) · \(AssistantWords.priceUnknown.said)" : AssistantWords.priceUnknown.said
            }
            private static func formatCents(_ cents: Int, currency: String) -> String {
                "\((Double(cents) / 100.0).formatted(.number.precision(.fractionLength(cents % 100 == 0 ? 0 : 2)).grouping(.never).locale(Locale(identifier: "en_US_POSIX")))) \(currency)"
            }
        }
        public var messagesToday, tokensToday, dailyLimitMicros: Int?; public var spentTodayMicros: Int; public var currency: String; public var causes: [CauseSpend]; public var isUnknownPrice: Bool
        public init(messagesToday: Int? = nil, tokensToday: Int? = nil, spentTodayMicros: Int = 0, dailyLimitMicros: Int? = nil, currency: String = "$", causes: [CauseSpend] = [], isUnknownPrice: Bool = false) {
            self.messagesToday = messagesToday; self.tokensToday = tokensToday; self.spentTodayMicros = spentTodayMicros; self.dailyLimitMicros = dailyLimitMicros; self.currency = currency; self.causes = causes; self.isUnknownPrice = isUnknownPrice
        }
        public var hasUnknownPrice: Bool { isUnknownPrice || causes.contains(where: \.isUnknownPrice) }
        public func spentDisplay(formattedKnown: String) -> (text: String, isKnown: Bool) { spentTodayMicros == 0 && hasUnknownPrice ? (AssistantWords.priceUnknown.said, false) : (formattedKnown, true) }
    }

    public struct Connection: Identifiable, Equatable, Sendable {
        public typealias ID = Identifier<Connection>
        public var id: ID
        public var name: String
        public var added: Date
        public var commands: Int
        /// Whether nobody is signed in to it: its person never did, or the service no longer
        /// takes their sign-in. It offers nothing until they are.
        public var needsSignIn: Bool

        public init(id: ID, name: String, added: Date, commands: Int, needsSignIn: Bool = false) {
            self.id = id
            self.name = name
            self.added = added
            self.commands = commands
            self.needsSignIn = needsSignIn
        }
    }

    /// Something it can sign in to. It uses the login and never sees it.
    public struct Login: Identifiable, Equatable, Sendable {
        public typealias ID = Identifier<Login>
        public var id: ID
        public var name: String
        /// When the person typed it.
        public var typed: Date
        public var lastUsed: Date?

        public init(id: ID, name: String, typed: Date, lastUsed: Date? = nil) {
            self.id = id
            self.name = name
            self.typed = typed
            self.lastUsed = lastUsed
        }
    }

    public struct ManagerLogins: Equatable, Sendable {
        /// The manager's name.
        public var manager: String
        /// One of them by name, so the line says something.
        public var first: String
        public var count: Int

        public init(manager: String, first: String, count: Int) {
            self.manager = manager
            self.first = first
            self.count = count
        }
    }

    public struct Situation: Equatable, Sendable {
        public var name: String
        public var value: String

        public init(name: String, value: String) {
            self.name = name
            self.value = value
        }
    }

    public struct Learned: Identifiable, Equatable, Sendable {
        public typealias ID = Identifier<Learned>
        public var id: ID
        public var text: String
        /// Optional dated window for a time-relative fact (for example,
        /// "in 2 to 5 months · 17 Feb – 17 May"). Nil when undated.
        public var window: String?
        /// True when the person wrote or explicitly confirmed this fact (their word outranks
        /// model inference).
        public var confirmed: Bool

        public init(id: ID, text: String, window: String? = nil, confirmed: Bool = false) {
            self.id = id
            self.text = text
            self.window = window
            self.confirmed = confirmed
        }
    }

    /// Where it works: "The cloud machine", "always"; "This Mac", "in ~/Documents".
    public struct Place: Equatable, Sendable {
        public var name: String
        public var detail: String

        public init(name: String, detail: String) {
            self.name = name
            self.detail = detail
        }
    }

    public struct WorkspaceOption: Identifiable, Equatable, Sendable {
        public var id, name, profileId, profileName: String; public var isOwn, isCurrent: Bool
        public init(id: String, name: String, isOwn: Bool = false, isCurrent: Bool = false, profileId: String = "default", profileName: String = "Default") {
            self.id = id; self.name = name; self.isOwn = isOwn; self.isCurrent = isCurrent; self.profileId = profileId; self.profileName = profileName
        }
    }

    public struct Profile: Identifiable, Equatable, Sendable {
        public var id, name: String; public var isDefault: Bool; public var workspaceCount: Int
        public init(id: String, name: String, isDefault: Bool = false, workspaceCount: Int = 0) { self.id = id; self.name = name; self.isDefault = isDefault; self.workspaceCount = workspaceCount }
    }
}

public struct ModelChoice: Identifiable, Equatable, Sendable {
    public typealias ID = Identifier<ModelChoice>; public var id: ID; public var name, provider: String; public var isRecommended: Bool
    /// Facts from this catalogue read only. A display name or a cached row cannot establish a selection.
    public var isRequestModel = false
    public var isSetupFallback = false
    public var isEnabled = true
    public init(id: ID, name: String, provider: String, isRecommended: Bool = false) { self.id = id; self.name = name; self.provider = provider; self.isRecommended = isRecommended }
}

public enum WorkKind: String, Sendable, CaseIterable { case request, task, subtask, classifier }
public enum DayIntro: Equatable, Sendable { case notStarted, going, paused, done, unknown }

public struct PersonDay: Equatable, Sendable {
    public struct Window: Identifiable, Equatable, Sendable {
        public var id, label: String; public var startMinute, endMinute: Int; public var weekdays: UInt8
        public init(id: String, label: String, startMinute: Int, endMinute: Int, weekdays: UInt8 = 0) {
            self.id = id; self.label = label; self.startMinute = startMinute; self.endMinute = endMinute; self.weekdays = weekdays & 0b0111_1111
        }
    }
    public var zone: String; public var workdays: UInt8; public var starts, ends: Int?; public var quiet, focus: [Window]; public var intro: DayIntro
    public init(zone: String = "", workdays: UInt8 = 0, starts: Int? = nil, ends: Int? = nil, quiet: [Window] = [], focus: [Window] = [], intro: DayIntro = .notStarted) {
        self.zone = zone; self.workdays = workdays & 0b0111_1111; self.starts = starts; self.ends = ends; self.quiet = quiet; self.focus = focus; self.intro = intro
    }
    public var hasSchedule: Bool { (starts != nil && ends != nil && workdays != 0) || !quiet.isEmpty || !focus.isEmpty }
    public var trimmedZone: String? { let t = zone.trimmingCharacters(in: .whitespacesAndNewlines); return t.isEmpty ? nil : t }
    public var hasAnything: Bool { trimmedZone != nil || hasSchedule }
}
