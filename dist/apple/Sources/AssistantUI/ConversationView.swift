import AssistantCore
import QuickLook
import SwiftUI

/// A conversation: its pieces from the oldest at the top to the newest at the foot, where the
/// view rests.
public struct ConversationView: View {
    private let chat: Chat
    /// For a picture of the secret's field filled; see `SecretCard.pictured`.
    private let picturedSecret: String
    /// A line that stands at the conversation's beginning and scrolls with it, where the window has
    /// no room to keep it in sight above.
    private let head: String?
    /// Whether what scrolls out under the conversation's foot fades into the ground there. A phone
    /// whose Field stands under it wants no fade; one whose strip or lines stand between them has
    /// the conversation close on its own edge instead.
    private let footFade: Bool
    @Environment(AssistantModel.self) private var model
    @Environment(\.wording) private var wording
    /// Whether the conversation's end is in sight: the person has not scrolled away from it.
    @State private var atEnd = true
    /// Whether something came or grew under what the person scrolled up to.
    @State private var moreBelow = false
    /// Whether the height of the line that said an answer was being written is kept after
    /// the answer ended, so that nothing above it moves. The next piece takes its place.
    @State private var keepsFoot = false
    /// Whether the steps of the turn at work are shown under its line. A person opens them.
    @State private var stepsOpen = false
    /// How tall what shows of the conversation is, once its scroll view has said so: a turn's
    /// opened steps take a share of it. Nothing until then.
    @State private var shownTall: CGFloat = 0
    /// How many scrolls the view has asked for itself to bring the end back, and not yet seen through.
    /// Where one of them puts the conversation is never the person scrolling away from the end.
    @State private var ownScrolls = 0

    /// Whether a piece's menu answers the piece where it stands. The main chat does: the field the
    /// answer stands above is its own. Elsewhere, where the conversation has no field of its own,
    /// answering leads to the chat the person answers in, so that the press answers what was pressed.
    var answersInPlace = true

    public init(chat: Chat, picturedSecret: String = "", head: String? = nil, answersInPlace: Bool = true,
                footFade: Bool = true) {
        self.chat = chat
        self.picturedSecret = picturedSecret
        self.head = head
        self.answersInPlace = answersInPlace
        self.footFade = footFade
    }

    public var body: some View {
        let conversation = model.conversation(chat)
        // The reply its model is writing now: the newest piece, while an answer is being written.
        let written = conversation.isAnswering ? conversation.items.last?.id : nil
        let rows = conversation.rows(in: chat, wording)
        let ready = chat == .main ? model.tasks(.readyForReview).count : 0
        // What came while the person was away stands at the top of the stretch that came since.
        let since = chat == .main ? model.sinceLeft : nil
        let sinceFirst = since.flatMap { conversation.first(since: $0.left) }
        let sinceRow = sinceFirst.flatMap { first in rows.first { $0.item == first }?.id }
        // Under the newest reply whose model gave no answer for the key's sake: the way back to the key.
        let way = model.replyWay(in: chat)
        GeometryReader { area in
            ScrollViewReader { reader in
                ScrollView {
                    VStack(alignment: .leading, spacing: 0) {
                      VStack(alignment: .leading, spacing: rowSpacing) {
                        if let head {
                            Text(head).font(.small12).foregroundStyle(Token.ink3).accessibilityLabel(head.spoken)
                        }
                        if conversation.isLoaded, rows.isEmpty, !setsUp, !showsProviderStep, !showsProposedTasks { empty }
                        #if os(macOS)
                        ForEach(Array(rows.enumerated()), id: \.element.id) { index, row in
                            if let since, row.id == sinceRow { SinceLeftCard(since: since) }
                            if row.isQuickQuestion, index == rows.indices.last, showTurn(in: conversation) {
                                rosterTurn(conversation)
                            }
                            VStack(alignment: .leading, spacing: 0) {
                                RowView(row: row, chat: chat, picturedSecret: picturedSecret, answersInPlace: answersInPlace,
                                        way: way?.item == row.item ? way : nil)
                            }
                            .padding(.top, row.rosterGap(after: index > 0 ? rows[index - 1] : nil))
                            .id(row.id)
                        }
                        #else
                        if let agent = liveAgent, let thing = agent.live {
                            let shadowedByMessage = model.liveThings(in: chat).contains { $0.mountKey == thing.mountKey }
                            LiveThingPlace(thing: thing, allowsInline: !shadowedByMessage)
                        }
                        ForEach(rows) { row in
                            if let since, row.id == sinceRow { SinceLeftCard(since: since) }
                            RowView(row: row, chat: chat, picturedSecret: picturedSecret, answersInPlace: answersInPlace, way: way?.item == row.item ? way : nil)
                                .id(row.id)
                                // Where a piece is brought into view, by a line that leads to it: the
                                // id its scroll asks for. It stands on the row, as no two pieces share one.
                        }
                        #endif
                        if let since, sinceRow == nil, conversation.isLoaded { SinceLeftCard(since: since) }
                        // Her message stands and no turn has taken it up for a while: one quiet line
                        // says so under it. Where a step of the first start is shown, that step says why.
                        if model.isNotTakenUp(chat), !setsUp {
                            Fine(words: AssistantWords.notTakenUp.said)
                                .frame(maxWidth: .infinity, alignment: .trailing)
                                // In under the person's own bubble, which is inset by its own room.
                                .padding(.trailing, Measure.pieceInset)
                        }
                        // What stands between the person and a first answer is said where that answer would stand.
                        if chat == .main { SetupStep() }
                        if showsProposedTasks { ProposedTasksCard() }
                        #if os(macOS)
                        if rows.last?.isQuickQuestion != true, showTurn(in: conversation) || keepsFoot {
                            rosterTurn(conversation)
                                .opacity(showTurn(in: conversation) ? 1 : 0)
                                .accessibilityHidden(!showTurn(in: conversation))
                        }
                        if ready > 0, model.openedTask.id == nil { RosterReviewRow(ready: ready).padding(.top, 9) }
                        #else
                        if conversation.isAnswering || keepsFoot {
                            // One line says what the turn does now; a press opens its steps so far.
                            TurnLine(turn: conversation.isAnswering ? turn(of: conversation) : nil, open: $stepsOpen,
                                     tallest: shownTall > 0 ? (shownTall * Measure.stepsShare).rounded(.down) : .infinity)
                                .padding(.leading, Measure.pieceInset)
                                .opacity(conversation.isAnswering ? 1 : 0)
                                .accessibilityHidden(!conversation.isAnswering)
                        }
                        if ready > 0 { ReviewLine(ready: ready) }
                        #endif
                        if let problem = model.problem {
                            ProblemLine(problem: problem)
                        }
                      }
                      Color.clear.frame(height: columnFoot).id("end")
                    }
                    #if os(macOS)
                    .padding(.horizontal, Measure.rosterConversationGutter)
                    .padding(.top, chat == .main ? 0 : 18)
                    .environment(\.rosterTranscriptWidth, max(0, area.size.width - 2 * Measure.rosterConversationGutter))
                    #else
                    .frame(maxWidth: Measure.column)
                    .padding(.horizontal, Measure.rowGutter)
                    #endif
                    .frame(maxWidth: .infinity)
                    .frame(minHeight: area.size.height, alignment: contentAlignment)
                }
                .defaultScrollAnchor(.bottom)
                // What scrolls out under the bar above or the field below leaves softly: no piece is
                // cut flat there, its round corners made square.
                #if os(macOS)
                .scrollIndicators(.hidden)
                .overlay(alignment: .top) {
                    LinearGradient(colors: [RosterColor.ground, RosterColor.ground.opacity(0)], startPoint: .top, endPoint: .bottom)
                        .frame(height: 10).allowsHitTesting(false).accessibilityHidden(true)
                }
                #else
                .overlay(alignment: .top) { EdgeFade(edge: .top) }
                .overlay(alignment: .bottom) {
                    if footFade { EdgeFade(edge: .bottom) }
                }
                #endif
                // Where the conversation rests is held by hand: when the conversation, or what
                // shows of it, changes its height while the person is at the end, the end is brought
                // back at once, whatever the reading says of where the view rests; and only a
                // scroll takes a person away from the end, or back to it.
                // A scroll view whose place is read all the time does not keep its end by itself on
                // an iPhone: it opened at its oldest piece and lost its newest to the keyboard.
                .onScrollGeometryChange(for: Resting.self) { place in
                    Resting(tall: place.contentSize.height, shown: place.containerSize.height,
                            below: place.contentSize.height - place.visibleRect.maxY)
                } action: { was, now in
                    if shownTall != now.shown { shownTall = now.shown }
                    if was.tall != now.tall || was.shown != now.shown {
                        if atEnd { rest(reader) }
                    } else {
                        // The end is in sight while what shows reaches to within two lines of it.
                        let inSight = now.below <= 40
                        // A scroll the view asked for itself, set before the conversation is laid out,
                        // may throw a long one to its top for a moment: that is not the person leaving.
                        if atEnd != inSight, inSight || ownScrolls == 0 { atEnd = inSight }
                        if inSight, moreBelow { moreBelow = false }
                    }
                }
                .onAppear { rest(reader) }
                // The height the conversation has changes when a bar or the keyboard comes or goes, and
                // a scroll view does not tell its reader of every such step: a chat that is the first
                // thing its window shows gets its bar's height in the pass that lays the window out, and
                // the reader above is not called for it. The height itself says so here.
                .onChange(of: area.size.height) {
                    if atEnd { rest(reader) }
                }
                // Scrolled up, the view stays where the person put it, and a quiet mark says that
                // more came below. A press on it brings the end back.
                .overlay(alignment: .bottom) {
                    if moreBelow {
                        Button {
                            moreBelow = false
                            atEnd = true
                            reader.scrollTo("end", anchor: .bottom)
                        } label: {
                            Tag(words: AssistantWords.moreBelow.said)
                        }
                        .buttonStyle(.plain)
                        .padding(.bottom, 8)
                    }
                }
                .onChange(of: conversation.items.last) {
                    if !atEnd, !newestIsOwn(conversation) { moreBelow = true }
                }
                .onChange(of: conversation.isAnswering) { was, now in
                    keepsFoot = was && !now
                    // The next turn's steps are closed until its person opens them.
                    if !now { stepsOpen = false }
                }
                .onChange(of: chat) {
                    keepsFoot = false
                    stepsOpen = false
                    moreBelow = false
                    // Another conversation opens on its newest piece, wherever the last one was left.
                    atEnd = true
                    reader.scrollTo("end", anchor: .bottom)
                }
                .onChange(of: rows.last?.id) {
                    keepsFoot = false
                    // A new piece brings the end into view for a person who stands at it, or who sent
                    // it. At once: an eased scroll to the end begins at the conversation's top.
                    guard atEnd || newestIsOwn(conversation) else { return }
                    atEnd = true
                    reader.scrollTo("end", anchor: .bottom)
                }
                .onChange(of: model.shownItem) {
                    guard let item = model.shownItem else { return }
                    // Scrolled at once: an eased scroll is dropped for a row that is not laid out yet,
                    // and a line leads to a piece far from the end of a long conversation.
                    reader.scrollTo("piece-\(item)", anchor: .center)
                    model.shownItem = nil
                }
            }
        }
        .environment(\.writtenPiece, written)
    }

    #if os(macOS)
    private let rowSpacing: CGFloat = 0, columnFoot: CGFloat = 10
    private var contentAlignment: Alignment { chat == .main ? .bottomLeading : .topLeading }

    private func showTurn(in conversation: Conversation) -> Bool {
        conversation.isAnswering || (liveAgent?.state == .working && turn(of: conversation) != nil)
    }

    private func rosterTurn(_ conversation: Conversation) -> some View {
        TurnLine(turn: turn(of: conversation), open: $stepsOpen,
                 tallest: shownTall > 0 ? shownTall * Measure.stepsShare : .infinity)
            .padding(.top, 10).padding(.leading, 1)
    }
    #else
    private let rowSpacing: CGFloat = 8, columnFoot = Measure.columnFoot
    private var contentAlignment: Alignment { .bottom }
    #endif

    /// What the turn at work does, as the newest reply that says so carries it.
    private func turn(of conversation: Conversation) -> Message.Turn? {
        for item in conversation.items.reversed() {
            if case .message(let message) = item.content, let turn = message.turn { return turn }
        }
        return nil
    }

    /// Whether the newest piece is what the person wrote themselves.
    private func newestIsOwn(_ conversation: Conversation) -> Bool {
        if case .message(let message)? = conversation.items.last?.content { message.author == .person } else { false }
    }

    /// Bring the conversation's end into view: at once, and once more when the window has finished
    /// what it is laying out, if the person still rests at the end. An end set in the middle of a
    /// layout pass is set for a height that is still changing, and stays where it was put.
    private func rest(_ reader: ScrollViewProxy) {
        ownScrolls += 1
        reader.scrollTo("end", anchor: .bottom)
        Task { @MainActor in
            if atEnd { reader.scrollTo("end", anchor: .bottom) }
            ownScrolls -= 1
        }
    }

    private var liveAgent: SubAgent? {
        if case .subAgent(let id) = chat { model.subAgent(id) } else { nil }
    }

    private var showsProposedTasks: Bool { chat == .main && !model.proposals.isEmpty && !model.isInSetupProcess }
    private var showsProviderStep: Bool { chat == .main && model.keyStep != nil }
    private var setsUp: Bool {
        guard chat == .main else { return false }
        return switch model.setup { case .unknown, .ready: false; default: true }
    }

    @ViewBuilder private var empty: some View {
        if let agent = liveAgent, let guidance = model.steeringGuidance(for: chat) {
            VStack(spacing: 8) {
                SubAgentStatusPill(badge: SubAgentStatusBadge(state: agent.state), isWriting: model.isWriting(chat))
                Text(agent.title).font(.tilo(15, .semibold)).foregroundStyle(Token.ink).multilineTextAlignment(.center)
                Text(guidance).font(.body14).foregroundStyle(Token.ink2).multilineTextAlignment(.center)
            }.frame(maxWidth: .infinity).padding(.bottom, 40)
        } else if chat == .main, model.introStarting {
            HStack(spacing: 10) { ProgressView().controlSize(.small); Text(AssistantWords.introStarting.said).font(.body14).foregroundStyle(Token.ink2) }
                .padding(.leading, Measure.pieceInset).padding(.bottom, 12).accessibilityElement(children: .combine)
        } else {
            VStack(spacing: 6) {
                Mark(side: 28)
                Text(AssistantWords.nothingYet.said).font(.tilo(15, .semibold)).foregroundStyle(Token.ink)
                Text(AssistantWords.nothingYetBody.said).font(.body14).foregroundStyle(Token.ink2)
                if chat == .main, model.setup == .ready, !model.isInSetupProcess { ProposeTasksPromptButton().padding(.top, 8) }
            }.frame(maxWidth: .infinity).padding(.bottom, 40)
        }
    }
}

struct ProblemLine: View {
    let problem: String; @Environment(AssistantModel.self) private var model
    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 10) {
            Text(problem).font(.small125).foregroundStyle(Token.you).fixedSize(horizontal: false, vertical: true).frame(maxWidth: .infinity, alignment: .leading)
            if let mend = model.onePressSetup { Button(Self.words(for: mend).said) { model.mend() }.buttonStyle(BoxButtonStyle(isMain: true)).fixedSize() }
            Button { model.dismissProblem() } label: { Glyph(.x, side: 11).contentShape(Rectangle().inset(by: -7)) }
                .buttonStyle(.plain).foregroundStyle(Token.ink3).accessibilityLabel(AssistantWords.close.said).tip(AssistantWords.close.said)
        }
        .padding(.horizontal, 12).padding(.vertical, 8).background(Token.youTint, in: RoundedRectangle(cornerRadius: Measure.rowRadius))
        .frame(maxWidth: Measure.column).padding(.horizontal, Measure.rowGutter)
    }
    static func words(for setup: Setup) -> AssistantWords {
        switch setup { case .needsProvider: .linkAnother; case .needsModel: .chooseModel; case .noAssistant: .tryAgain; default: .open }
    }
}

/// What of a conversation's scroll view says where it rests: how tall the conversation is, how
/// tall what shows of it is, and how much of it lies under what shows.
private struct Resting: Equatable {
    var tall: CGFloat
    var shown: CGFloat
    var below: CGFloat
}

/// One thing the conversation draws under another.
private struct RowView: View {
    let row: Conversation.Row
    let chat: Chat
    let picturedSecret: String
    /// Whether a piece's menu answers the piece where it stands, or leads to the chat to answer it in.
    var answersInPlace = true
    /// The way back to the key that stands under this piece, where one does.
    var way: AssistantModel.ReplyWay?
    @Environment(AssistantModel.self) private var model

    #if os(macOS)
    @Environment(\.wording) private var wording
    private func caption(for id: Item.ID, fallback: String) -> String {
        guard let item = model.conversation(chat).items.first(where: { $0.id == id }),
              case .message(let message) = item.content, case .mainAgent(let context) = message.author
        else { return fallback }
        switch context {
        case .job: return String(localized: "The job, from the assistant")
        case .instruction:
            return String(localized: "Assistant, \(RosterChatSummary.clock(item.at, wording)), while it worked")
        }
    }
    #endif

    var body: some View {
        switch row {
        case .mark(let words, _):
            #if os(macOS)
            Text(words).font(.system(size: 11.5)).lineHeight(.exact(points: 16)).foregroundStyle(RosterColor.ink3)
                .frame(maxWidth: .infinity).accessibilityAddTraits(.isHeader)
            #else
            TimeMark(words: words)
            #endif
        case .task(let line, let isImportant, let before):
            #if os(macOS)
            RosterTaskRow(line: line, important: isImportant, before: before, chat: chat)
            #else
            TaskLineView(line: line, isImportant: isImportant, before: before, chat: chat)
            #endif
            if let replies = model.openReplies[before] {
                Replies(replies: replies)
            } else if model.readingReplies?.line == before {
                // Read from a piece the Tasks panel shows whole: they stand over that piece, and
                // here the line it belongs to says so, so that the press is not a press on nothing.
                Fine(words: AssistantWords.showingReplies.said)
                    .padding(.leading, 27)
            }
        case .caption(let words, let id):
            #if os(macOS)
            HStack(spacing: 6) {
                RosterTile(.main, size: .x)
                Text(caption(for: id, fallback: words)).font(.system(size: 11.5)).lineHeight(.exact(points: 16)).foregroundStyle(RosterColor.ink3)
            }
            .padding(.trailing, 4).frame(maxWidth: .infinity, alignment: .trailing)
            #else
            Fine(words: words)
            #endif
        case .piece(let item, let marked):
            if marked { ImportantMark() }
            #if os(macOS)
            if let activity = item.activity {
                RosterEventRow(activity: activity)
            } else {
                PieceView(item: item, picturedSecret: picturedSecret, answersInPlace: answersInPlace)
            }
            #else
            PieceView(item: item, picturedSecret: picturedSecret, answersInPlace: answersInPlace)
            #endif
            if let failed = model.failedSend(for: item.id) {
                FailedSendLine(failed: failed)
            }
            if let way { ReplyWayButton(offered: way) }
        }
    }
}

/// A task's replies, open under its line: each as the conversation shows a piece, set in under
/// the line's arrow with a thread beside them.
struct Replies: View {
    let replies: [Item]

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            if replies.isEmpty { Fine(words: AssistantWords.noReplies.said) }
            ForEach(replies) { PieceView(item: $0, picturedSecret: "", answersInPlace: false) }
        }
        .padding(.leading, 27)
        .overlay(alignment: .leading) {
            RoundedRectangle(cornerRadius: 1).fill(Token.line).frame(width: 2).padding(.leading, 7)
                .accessibilityHidden(true)
        }
    }
}

struct TaskRepliesSheet: View {
    let reading: AssistantModel.Replies; @Environment(AssistantModel.self) private var model
    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 8) {
                Glyph(.into).foregroundStyle(Token.ink3)
                Text(title).font(.title15).foregroundStyle(Token.ink).lineLimit(2).accessibilityAddTraits(.isHeader)
                Spacer(minLength: 0)
                Button(AssistantWords.close.said) { model.stopReadingReplies() }.font(.tilo(14, .medium)).buttonStyle(.plain).foregroundStyle(Token.asst)
            }.padding(.horizontal, 16).padding(.top, 14).padding(.bottom, 10)
            Hairline()
            ScrollView {
                VStack(alignment: .leading, spacing: 8) {
                    if let replies = reading.items { Replies(replies: replies) }
                    else { HStack(spacing: 10) { ProgressView().controlSize(.small); Fine(words: AssistantWords.showingReplies.said) }.padding(.top, 4) }
                }.padding(.horizontal, 16).padding(.vertical, 12).frame(maxWidth: .infinity, alignment: .leading)
            }
        }.background(Token.content)
        #if os(macOS)
        .frame(minWidth: 360, idealWidth: 480, minHeight: 240, idealHeight: 420)
        #endif
        .onDisappear { model.stopReadingReplies() }
    }
    private var title: String {
        let items = model.conversation(reading.chat).items
        guard let i = items.firstIndex(where: { $0.id == reading.line }), let task = items[i...].lazy.compactMap(\.task).first(where: { $0.task == reading.task }) else { return AssistantWords.subAgents.said }
        return task.title
    }
}

/// One piece of a conversation, as the drawing draws its kind.
private struct PieceView: View {
    let item: Item
    let picturedSecret: String
    /// Whether its menu answers it where it stands, or leads to the chat to answer it in.
    var answersInPlace = true
    @Environment(\.writtenPiece) private var writtenPiece
    @Environment(AssistantModel.self) private var model

    var body: some View {
        switch item.content {
        case .message(let message):
            MessageView(message: message, item: item, isWritten: item.id == writtenPiece,
                        answersInPlace: answersInPlace)
        case .report(let line):
            Bubble(answersInPlace: answersInPlace, words: PieceWords(of: item.id, line)) { MarkdownText(text: line) }
        case .reminder(let words):
            Bubble(answersInPlace: answersInPlace, words: PieceWords(of: item.id, words)) { MarkdownText(text: words) }
        case .question(let asked):
            #if os(macOS)
            RosterQuestion(question: asked, piece: item.id)
            #else
            Bubble(answersInPlace: answersInPlace, words: PieceWords(of: item.id, asked.text)) { MarkdownText(text: asked.text) }
                // Read out as what it is: a question, and that it waits.
                .modifier(WaitsForAnswer(waits: asked.waits))
            QuickAnswers(choices: CardActionCopy.questionChoices(asked.choices), chosen: asked.answer) {
                model.answer(asked.id, with: $0.id)
            }
            #endif
        case .secret(let asked):
            SecretCard(request: asked, pictured: picturedSecret)
        case .connection(let offered):
            ConnectionCard(offer: offered)
        case .event(let card):
            #if os(macOS)
            if card.automation.sort == .scheduled, card.text.isEmpty, card.settled == nil {
                RosterScheduledEvent(card: card)
            } else { AutomationCardView(card: card) }
            #else
            AutomationCardView(card: card)
            #endif
        case .brief(let brief):
            BriefView(brief: brief, isImportant: item.isImportant)
            if !brief.live.isEmpty || !brief.attachments.isEmpty || !item.offers.isEmpty {
                MessageView(message: Message(.assistant, "", attachments: brief.attachments, live: brief.live),
                            item: item, answersInPlace: answersInPlace)
            }
        }
    }
}

/// Reads a question out as one that waits, while it does.
private struct WaitsForAnswer: ViewModifier {
    let waits: Bool

    func body(content: Content) -> some View {
        if waits {
            content.accessibilityElement(children: .combine).accessibilityValue(AssistantWords.waitsForAnswer.said)
        } else {
            content
        }
    }
}

/// Reads a bubble out as the person's own words, when it is.
private struct SaidByPerson: ViewModifier {
    let words: String?

    func body(content: Content) -> some View {
        if let words {
            content.accessibilityElement(children: .ignore).accessibilityLabel("\(AssistantWords.you.said): \(words)")
                .accessibilityAddTraits(.isStaticText)
        } else {
            content
        }
    }
}

/// Words from the person, the assistant or the main agent, with what came with them.
private struct MessageView: View {
    let message: Message
    /// The piece these words are.
    let item: Item
    private var piece: Item.ID { item.id }
    /// Whether its model is writing it now.
    var isWritten = false
    /// Whether its menu answers it where it stands, or leads to the chat to answer it in.
    var answersInPlace = true
    @Environment(AssistantModel.self) private var model
    /// The file a press on its tag fetched, shown by the system's own viewer.
    @State private var shown: URL?

    var body: some View {
        if let answered = message.answers {
            // The message this one answers stands above its words; a press goes there.
            Button {
                model.shownItem = answered.piece
            } label: {
                AnsweredLine(answered: answered)
            }
            .buttonStyle(.plain)
            .frame(maxWidth: Measure.bubbleWidth, alignment: message.author == .person ? .trailing : .leading)
            .frame(maxWidth: .infinity, alignment: message.author == .person ? .trailing : .leading)
        }
        if !message.text.isEmpty {
            Bubble(tone: tone, answersInPlace: answersInPlace,
                   words: PieceWords(of: piece, message.text), marks: true) {
                if isAddress {
                    // An address alone is shown as what it is, letter by letter.
                    Text(message.text).font(.tiloMono(12.5))
                } else {
                    // What a person wrote stands as they wrote it; a reply that is being written is read as it will stand.
                    MarkdownText(text: message.text, isWritten: isWritten && message.author != .person)
                }
            }
            // The person's own words are read out as theirs; everything else in a conversation is
            // whoever it is with, or says who it is from in the line above it.
            #if os(macOS)
            .environment(\.rosterJob, message.author == .mainAgent(.job))
            #endif
            .modifier(SaidByPerson(words: message.author == .person ? Markdown.plain(message.text) : nil))
        }
        if let reference = message.windowReference {
            WindowReferenceView(reference: reference)
                .frame(maxWidth: Measure.bubbleWidth, alignment: .trailing)
                .frame(maxWidth: .infinity, alignment: .trailing)
        }
        if !attachments.isEmpty {
            Flow(spacing: 8, lineSpacing: 6) {
                ForEach(attachments) { attachment in
                    Button {
                        Task {
                            if let file = await model.file(of: attachment.id) { shown = file }
                        }
                    } label: {
                        #if os(macOS)
                        HStack(spacing: 6) {
                            RosterIcon("i-file", size: 14).foregroundStyle(RosterColor.ink2)
                            Text(attachment.words()).font(.system(size: 12, weight: .medium))
                        }
                        .foregroundStyle(RosterColor.ink).padding(.leading, 7).padding(.trailing, 9)
                        .frame(height: 26).background(RosterColor.bubble, in: RoundedRectangle(cornerRadius: 7, style: .circular))
                        #else
                        Tag(words: attachment.words())
                        #endif
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel("\(AssistantWords.attachment.said): \(attachment.words())")
                }
            }
            .frame(maxWidth: .infinity, alignment: message.author == .person ? .trailing : .leading)
            // Quick Look on the Mac, the system's viewer on the phone: a file is looked at there.
            .quickLookPreview($shown)
        }
        ForEach(message.live) { thing in
            #if os(macOS)
            RosterLiveCard(thing: thing, item: item, allowsInline: true)
                .padding(.top, message.text.isEmpty ? 0 : 5)
            #else
            LiveThingPlace(thing: thing)
            #endif
        }
        #if os(macOS)
        if !item.offers.isEmpty, !message.live.contains(where: { $0.preview?.showsOffers == true }) {
            Flow(spacing: 6, lineSpacing: 6) {
                ForEach(item.offers) { offer in
                    Button { model.press(offer.id, of: piece, in: model.chat ?? .main) } label: {
                        Text(offer.title).font(.system(size: 12.5, weight: .medium))
                            .padding(.horizontal, 12).frame(minHeight: 28)
                            .background(RosterColor.card, in: Capsule(style: .circular))
                            .overlay { Capsule(style: .circular).strokeBorder(RosterColor.border) }
                    }.buttonStyle(.plain)
                }
            }.padding(.top, 6)
        }
        #endif
    }

    private var attachments: [Attachment] {
        #if os(macOS)
        let embedded = Set(message.live.compactMap { $0.preview?.attachmentName })
        return message.attachments.filter { !embedded.contains($0.name) }
        #else
        message.attachments
        #endif
    }

    private var tone: BubbleTone {
        switch message.author {
        case .person: .me
        case .assistant: .plain
        case .mainAgent: .lead
        }
    }

    private var isAddress: Bool {
        let text = message.text.trimmingCharacters(in: .whitespacesAndNewlines)
        return !text.contains(" ") && !text.contains("\n") && (text.hasPrefix("https://") || text.hasPrefix("http://"))
    }
}

private struct FailedSendLine: View {
    let failed: AssistantModel.FailedSend; @Environment(AssistantModel.self) private var model
    var body: some View {
        HStack(spacing: 8) {
            Text(failed.reason).font(.small12).foregroundStyle(Token.you).fixedSize(horizontal: false, vertical: true)
            Button(AssistantWords.tryAgain.said) { model.retrySend(failed.id, in: failed.chat) }.buttonStyle(BoxButtonStyle(isMain: true)).fixedSize()
            Button { model.dismissFailedSend(failed.id, in: failed.chat) } label: { Glyph(.x, side: 11).contentShape(Rectangle().inset(by: -6)) }
                .buttonStyle(.plain).foregroundStyle(Token.ink3).accessibilityLabel(AssistantWords.close.said).tip(AssistantWords.close.said)
        }.frame(maxWidth: .infinity, alignment: .trailing).padding(.trailing, Measure.pieceInset)
    }
}

enum CardActionCopy {
    static let removeAutomationTitle = "Remove automation", removeAutomationNote = "Automation removed"
    static let removeAutomationSettled = "Automation removed. It will not act again; past actions stay as they were."
    static let removeAutomationHint = "Removes this automation so it stops firing. Past actions stay as they were."
    static let undoSingleActionTitle = "Undo this action", undoLastActionTitle = "Undo last action"
    static let undoLastActionHint = "Reverses only the last action without removing this automation."
    static func eventChoiceTitle(for c: Choice) -> String {
        if c.id.value == "undo", c.title == AssistantWords.undo.said { return removeAutomationTitle }
        return (c.id.value == "undo-action" || c.id.value == "undo-last") ? undoLastActionTitle : c.title
    }
    static func eventChoiceHint(for c: Choice) -> String? {
        c.id.value == "undo" ? removeAutomationHint : (c.id.value == "undo-action" || c.id.value == "undo-last") ? undoLastActionHint : nil
    }
    static func eventSettledText(for s: EventCard.Settled) -> String { s == .undone ? removeAutomationSettled : AssistantWords.asksEachTime.said }
    static func questionChoices(_ choices: [Choice]) -> [Choice] {
        choices.map { $0.id.value == "undo" && $0.title == AssistantWords.undo.said ? Choice(id: $0.id, title: undoSingleActionTitle, isMain: $0.isMain) : $0 }
    }
}

struct AutomationCardView: View {
    let card: EventCard; @Environment(AssistantModel.self) private var model; @Environment(\.wording) private var wording
    var body: some View {
        if !card.text.isEmpty { Bubble { MarkdownText(text: card.text) } }
        CardBox(name: card.automation.title, note: card.settled == .undone ? CardActionCopy.removeAutomationNote : wording.state(card.automation)) {
            let tags = wording.cardTags(card.automation)
            if !tags.isEmpty { Flow(spacing: 8, lineSpacing: 6) { ForEach(tags, id: \.self) { Tag(words: $0) } } }
            if let shown = card.shown { MarkdownText(text: shown) }
            if let settled = card.settled { Fine(words: CardActionCopy.eventSettledText(for: settled)) }
            if let chosen = card.answer, let c = card.choices.first(where: { $0.id == chosen }) {
                Fine(words: AssistantWords.youChose.said(["answer": CardActionCopy.eventChoiceTitle(for: c)]))
            } else if !card.choices.isEmpty {
                Flow(spacing: 8, lineSpacing: 8) {
                    ForEach(card.choices) { c in
                        let b = Button(CardActionCopy.eventChoiceTitle(for: c)) { model.answer(card.question, with: c.id) }.buttonStyle(BoxButtonStyle(isMain: c.isMain))
                        if let hint = CardActionCopy.eventChoiceHint(for: c) { b.accessibilityHint(hint) } else { b }
                    }
                }.accessibilityElement(children: .contain).accessibilityLabel(AssistantWords.waitsForAnswer.said)
            }
        }
    }
}

extension EnvironmentValues {
    /// The piece whose reply is being written now, in the conversation a view stands in.
    @Entry var writtenPiece: Item.ID?
}
