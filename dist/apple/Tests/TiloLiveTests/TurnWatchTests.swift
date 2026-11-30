#if os(macOS)
import AssistantCore
@testable import AssistantTilo
import TiloLive
import XCTest

/// What a device reads of the turn that writes a reply, from what Chat keeps with the reply:
/// what it does now, the steps it took, and how long each took.
final class TurnWatchTests: XCTestCase {
    private let began = Date(timeIntervalSince1970: 1_794_900_000)
    private let asked = #"{"$variant":"asked"}"#
    private let applied = #"{"$variant":"applied"}"#
    private let refused = #"{"$variant":"refused","why":"not_found"}"#
    private let taken = #"{"$variant":"taken"}"#

    /// A reply as Chat keeps it: its words, what Chat keeps of its work, and whether that work goes on.
    private struct Reply {
        var words: String
        var work: JSON
        var going: Bool
    }

    private func quoted(_ words: String) -> String {
        "\"" + words.replacingOccurrences(of: "\\", with: "\\\\").replacingOccurrences(of: "\"", with: "\\\"")
            .replacingOccurrences(of: "\n", with: "\\n") + "\""
    }

    /// A step's row. `tookMs` is the time Chat keeps with a row that ended, in whole milliseconds.
    private func row(_ id: String, _ sequence: Int, _ label: String, about resource: String, _ outcome: String,
                     tookMs: Int? = nil) -> String {
        let took = tookMs.map { ",\"took_ms\":\($0)" } ?? ""
        return "{\"id\":\(quoted(id)),\"sequence\":\(sequence),\"resource\":\(quoted(resource)),\"label\":\(quoted(label)),\"outcome\":\(outcome)\(took)}"
    }

    private func doing(_ did: String, about: String = "") -> String {
        "{\"$variant\":\"doing\",\"did\":\(quoted(did)),\"about\":\(quoted(about))}"
    }

    /// The assistant's reply: its words, the state of its work, a row for each step, its thinking.
    private func reply(_ words: String = "", state: String? = nil, since: Int = 1_794_900_000, trace: String = "[]",
                       thought: String = "", going: Bool = true,
                       file: StaticString = #filePath, line: UInt = #line) throws -> Reply {
        let stream = "{\"sequence\":1,\"reasoning\":\(quoted(thought)),\"progress\":\"\",\"finish\":null,\"detail\":\"\"}"
        let work = "{\"stream\":\(stream),\"state\":{\"state\":\(state ?? taken),\"since\":\(since)},\"trace\":\(trace),\"failure_detail\":null}"
        return Reply(words: words, work: try XCTUnwrap(JSON(text: work), file: file, line: line), going: going)
    }

    private func read(_ watch: inout TurnWatch, _ reply: Reply, now: Date) -> Message.Turn? {
        watch.read(work: reply.work, words: reply.words, of: "m1", began: began, going: reply.going, now: now)
    }

    func testATurnAsChatKeepsItWithTheReplyIsReadStepByStepInOrderWithHowEachEnded() throws {
        var watch = TurnWatch()
        let work = try XCTUnwrap(JSON(text: try KeptTurn.work()))
        let read = watch.read(work: work, words: "", of: "m1", began: began, going: true, now: began)
        let turn = try XCTUnwrap(read, "a reply whose turn took three steps says nothing of its turn")
        XCTAssertEqual(turn.now, .step("Append paragraph: word-processor"))
        XCTAssertEqual(turn.steps.map(\.words),
                       ["List: word-processor", "Append paragraph: word-processor", "Append paragraph: word-processor"])
        XCTAssertEqual(turn.steps.map(\.outcome), [.done, .done, .failed])
        XCTAssertEqual(turn.steps.map(\.took), [nil, nil, nil], "a step Chat keeps no time of, and this device never saw going, was given a time")
    }

    func testToolNamesFlatLiveAndPlainTagStateDecoding() throws {
        var watch = TurnWatch()
        for (i, (did, about, expected)) in [("tilo_read", "", "tilo_read"), ("tilo_ls", "", "tilo_ls"), ("tilo_do", "word-processor", "tilo_do: word-processor"),
                                            ("answer_with_document", "", "answer_with_document"), ("", "", nil as String?),
                                            ("Read", "Mail settings", "Read: Mail settings"), ("Add an account", "", "Add an account")].enumerated() {
            let s = read(&watch, try reply(state: doing(did, about: about), since: 1_794_900_000 + i), now: began + Double(i))
            XCTAssertEqual(s?.now, .step(expected)); XCTAssertEqual(s?.began, began)
        }
        var w2 = TurnWatch()
        let f1 = try XCTUnwrap(w2.read(work: try XCTUnwrap(JSON(text: #"{"state":{"$variant":"doing","did":"tilo_ls"}}"#)), words: "", of: "m-live", began: began, going: true, now: began))
        XCTAssertTrue(f1.now == .step("tilo_ls") && f1.steps.isEmpty)
        let f2 = try XCTUnwrap(w2.read(work: try XCTUnwrap(JSON(text: #"{"state":{"$variant":"doing","did":"tilo_read","about":"Notes"},"trace":[\#(row("s1", 1, "tilo_ls", about: "workspace", applied, tookMs: 120)),\#(row("s2", 2, "tilo_read", about: "Notes", asked))]}"#)), words: "", of: "m-live", began: began, going: true, now: began + 2))
        XCTAssertTrue(f2.now == .step("tilo_read: Notes") && f2.steps.map(\.words) == ["tilo_ls: workspace", "tilo_read: Notes"] && f2.steps.map(\.outcome) == [.done, .going])

        for (id, raw, expected) in [("m-p1", #"{"state":{"state":"doing","did":"tilo_ls"}}"#, "tilo_ls"),
                                    ("m-p2", #"{"state":{"state":"doing","did":"tilo_read","about":"Notes","since":1794900001}}"#, "tilo_read: Notes"),
                                    ("m-p3", #"{"state":{"$variant":"doing","did":"tilo_do","about":"Plan"}}"#, "tilo_do: Plan"),
                                    ("m-p4", #"{"state":{"state":{"$variant":"doing","did":"tilo_ls"},"since":1794900002}}"#, "tilo_ls")] {
            var w = TurnWatch()
            XCTAssertEqual(w.read(work: try XCTUnwrap(JSON(text: raw)), words: "", of: id, began: began, going: true, now: began)?.now, .step(expected), id)
        }
    }

    func testEveryStepIsCountedInTheOrderItWasTakenWhateverOrderItsRowsComeIn() throws {
        var watch = TurnWatch()
        let rows = (1...30).reversed().map { row("s\($0)", $0, "Read", about: "Part \($0)", applied) }.joined(separator: ",")
        let read30 = read(&watch, try reply(state: doing("Read", about: "Part 30"), trace: "[\(rows)]"), now: began)
        let turn = try XCTUnwrap(read30)
        XCTAssertEqual(turn.steps.count, 30)
        XCTAssertEqual(turn.steps.first?.words, "Read: Part 1")
        XCTAssertEqual(turn.steps.last?.words, "Read: Part 30")
        XCTAssertEqual(turn.now, .step("Read: Part 30"))
        // Chat keys a turn's rows by their ids: what stands under each id reads the same.
        var other = TurnWatch()
        let keyed = (1...3).map { "\"s\($0)\":" + row("s\($0)", $0, "Read", about: "Part \($0)", applied) }.joined(separator: ",")
        let same = read(&other, try reply(state: doing("Read"), trace: "{\(keyed)}"), now: began)
        XCTAssertEqual(same?.steps.map(\.words), ["Read: Part 1", "Read: Part 2", "Read: Part 3"])
    }

    func testAStepsTimeIsTheDevicesOwnAndAStepItNeverSawGoingHasNone() throws {
        var watch = TurnWatch()
        let first = "[\(row("s1", 1, "Look up", about: "Mail servers", asked))]"
        let going = read(&watch, try reply(state: doing("Look up"), trace: first), now: began)
        XCTAssertEqual(going?.steps.map(\.outcome), [.going])
        XCTAssertEqual(going?.steps.map(\.took), [nil])
        let both = "[\(row("s1", 1, "Look up", about: "Mail servers", applied)),\(row("s2", 2, "Add an account", about: "Mail", refused))]"
        let read2 = read(&watch, try reply(state: doing("Add an account"), since: 1_794_900_003, trace: both), now: began + 3.5)
        let ended = try XCTUnwrap(read2)
        XCTAssertEqual(ended.steps.map(\.outcome), [.done, .failed])
        XCTAssertEqual(ended.steps[0].took ?? -1, 3.5, accuracy: 0.001)
        XCTAssertNil(ended.steps[1].took, "a step first seen ended was given a time")
        // A later look changes no time that was taken.
        let read3 = read(&watch, try reply(state: doing("Add an account"), since: 1_794_900_003, trace: both), now: began + 60)
        let later = try XCTUnwrap(read3)
        XCTAssertEqual(later.steps[0].took ?? -1, 3.5, accuracy: 0.001)
    }

    func testAStepsTimeIsWhatItsRowKeepsAndTheDevicesClockOnlyWhereARowKeepsNone() throws {
        var watch = TurnWatch()
        // A step that only reads is first written already ended: no device ever sees it going.
        let listed = row("s1", 1, "List", about: "settings", applied, tookMs: 240)
        let goes = row("s2", 2, "Append paragraph", about: "word-processor", asked)
        let state = doing("Append paragraph", about: "word-processor")
        let first = read(&watch, try reply(state: state, trace: "[\(listed),\(goes)]"), now: began)
        XCTAssertEqual(first?.steps.map(\.took), [0.24, nil], "the time a row keeps was not read, or a step that goes was given one")
        // The change ends 3.5 s later by this device's clock; its row says how long its call took.
        let ended = row("s2", 2, "Append paragraph", about: "word-processor", applied, tookMs: 1900)
        let second = read(&watch, try reply(state: state, trace: "[\(listed),\(ended)]"), now: began + 3.5)
        XCTAssertEqual(second?.steps.map(\.took), [0.24, 1.9], "the device's own clock was read where the row keeps the step's time")
    }

    func testThinkingShowsItsNewestWordsTheReplysWordsTakeTheirPlaceAndAStepComesBack() throws {
        var watch = TurnWatch()
        let thought = "First the address.\nNow **looking** at the mail servers"
        let nothing = read(&watch, try reply(), now: began)?.now
        XCTAssertEqual(nothing, .thinking(""))
        let thinks = read(&watch, try reply(thought: thought), now: began + 1)?.now
        XCTAssertEqual(thinks, .thinking("Now looking at the mail servers"))
        let writes = read(&watch, try reply("Your mail", thought: thought), now: began + 2)?.now
        XCTAssertEqual(writes, .writing)
        let still = read(&watch, try reply("Your mail", thought: thought), now: began + 3)?.now
        XCTAssertEqual(still, .writing, "a look that found nothing new changed what the turn does")
        let step = try reply("Your mail", state: doing("Add an account", about: "Mail"), since: 1_794_900_004, thought: thought)
        let steps = read(&watch, step, now: began + 4)?.now
        XCTAssertEqual(steps, .step("Add an account: Mail"))
        let more = try reply("Your mail account is", state: doing("Add an account", about: "Mail"), since: 1_794_900_004, thought: thought)
        let again = read(&watch, more, now: began + 5)?.now
        XCTAssertEqual(again, .writing)
    }

    func testTheBeginningIsHeldByADeviceWhoseClockIsBehindAndAnEndedTurnIsForgotten() throws {
        var watch = TurnWatch()
        // The device's clock is twenty seconds behind its person's Tilo.
        let first = read(&watch, try reply(), now: began - 20)
        XCTAssertEqual(first?.began, began - 20)
        let second = read(&watch, try reply(thought: "more"), now: began - 15)
        XCTAssertEqual(second?.began, began - 20, "the count of the turn's time began again")
        let ended = read(&watch, try reply("Done.", going: false), now: began)
        XCTAssertNil(ended)
        // A turn that takes the message up again is a new one.
        let again = read(&watch, try reply(), now: began + 100)
        XCTAssertEqual(again?.began, began)
        XCTAssertEqual(again?.now, .thinking(""))
    }

    func testTheNewestWordsOfALongThoughtBeginAtAWord() {
        let long = (0..<400).map { "word\($0)" }.joined(separator: " ")
        let newest = TurnWatch.newest(of: long)
        XCTAssertTrue(newest.hasSuffix("word399"), newest)
        XCTAssertTrue(newest.hasPrefix("word"), newest)
        XCTAssertLessThan(newest.count, long.count)
        XCTAssertEqual(TurnWatch.newest(of: "One line.\n\n"), "One line.")
        XCTAssertEqual(TurnWatch.newest(of: ""), "")
    }

    /// A turn that goes on under a newer message of its person writes into a new reply, and Chat hands that
    /// reply the rows of the steps the turn took so far. The steps a device shows count on from them: the
    /// count does not begin again at each message, and a step keeps the time Chat keeps with its row.
    func testATurnThatGoesOnUnderANewerMessageCountsItsStepsOnInItsNewReply() throws {
        var watch = TurnWatch()
        let listed = row("s1", 1, "List", about: "word-processor", applied, tookMs: 400)
        // Under the first message: one step taken, a second going.
        let under = try reply(state: doing("tilo_do"), trace: "[\(listed),\(row("s2", 2, "Open", about: "word-processor", asked))]")
        let first = try XCTUnwrap(watch.read(work: under.work, words: "", of: "m1", began: began, going: true,
                                             now: began.addingTimeInterval(1)))
        XCTAssertEqual(first.steps.map(\.outcome), [.done, .going])

        // Its person writes again. The turn leaves the reply under the first message, whose work ends there ...
        let opened = row("s2", 2, "Open", about: "word-processor", applied, tookMs: 700)
        let left = try reply(trace: "[\(listed),\(opened)]", going: false)
        XCTAssertNil(watch.read(work: left.work, words: "", of: "m1", began: began, going: false, now: began.addingTimeInterval(2)),
                     "a reply its turn left still says a turn works on it")

        // ... and goes on in a new reply under the newer message, with the rows so far and a third step going.
        let later = began.addingTimeInterval(3)
        let third = row("s3", 3, "Append paragraph", about: "word-processor", asked)
        let on = try reply(state: doing("tilo_do"), since: 1_794_900_003, trace: "[\(listed),\(opened),\(third)]")
        let second = try XCTUnwrap(watch.read(work: on.work, words: "", of: "m2", began: later, going: true, now: later))
        XCTAssertEqual(second.steps.map(\.words),
                       ["List: word-processor", "Open: word-processor", "Append paragraph: word-processor"],
                       "the steps of a turn that went on began again under the newer message")
        XCTAssertEqual(second.steps.map(\.outcome), [.done, .done, .going])
        XCTAssertEqual(second.steps.map(\.took), [0.4, 0.7, nil], "a step that went along lost the time Chat keeps with its row")

        // The third step ends and a fourth begins: four, each once.
        let appended = row("s3", 3, "Append paragraph", about: "word-processor", applied, tookMs: 900)
        let more = try reply(state: doing("tilo_do"), since: 1_794_900_005,
                             trace: "[\(listed),\(opened),\(appended),\(row("s4", 4, "List", about: "tasks", asked))]")
        let last = try XCTUnwrap(watch.read(work: more.work, words: "", of: "m2", began: later, going: true,
                                            now: later.addingTimeInterval(2)))
        XCTAssertEqual(last.steps.map(\.id), ["s1", "s2", "s3", "s4"])
        XCTAssertEqual(last.steps.map(\.took), [0.4, 0.7, 0.9, nil])
    }

    func testTransitionsBackToThinkingBetweenToolRoundsEvenAfterIntroReplyText() throws {
        var watch = TurnWatch()
        let intro = "Let me check your inbox…"
        XCTAssertEqual(read(&watch, try reply(intro), now: began)?.now, .writing)
        XCTAssertEqual(read(&watch, try reply(intro, state: doing("tilo_read", about: "Mail"), since: 1_794_900_001, trace: "[\(row("s1", 1, "tilo_read", about: "Mail", asked))]"), now: began + 1)?.now, .step("tilo_read: Mail"))
        let done = "[\(row("s1", 1, "tilo_read", about: "Mail", applied, tookMs: 500))]"
        XCTAssertEqual(read(&watch, try reply(intro, state: taken, since: 1_794_900_002, trace: done), now: began + 2)?.now, .thinking(""))
        XCTAssertEqual(read(&watch, try reply(intro, state: taken, since: 1_794_900_002, trace: done, thought: "Checking inbox messages"), now: began + 3)?.now, .thinking("Checking inbox messages"))
    }
}
#endif
