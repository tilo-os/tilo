import Foundation
#if canImport(JavaScriptCore)
import JavaScriptCore
#endif
@testable import TiloLive
import XCTest

final class TaskHandoffTests: XCTestCase {
    private let scope = TaskHandoff.Scope(person: "ada", workspace: "studio")
    private let id = "root-fjqi4yze/i0152f6"
    private let submission = UUID()

    private var task: TaskHandoff { TaskHandoff(scope: scope, id: id) }

    func testContextSuggestionConsentIsExplicitAndSeparateFromAQuestion() throws {
        let old = try JSON.object(["proposals": []]).decode(InitiativeProposals.self)
        XCTAssertFalse(old.contextSuggestions)
        XCTAssertEqual(old.draftSeconds, 0)
        let proposal: JSON = ["id": "p1", "title": "Check the schedule", "kind": "review",
                              "state": "proposed", "fromContext": true]
        let live = try JSON.object(["proposals": .array([proposal]), "contextSuggestions": true, "draftSeconds": 90]).decode(InitiativeProposals.self)
        XCTAssertTrue(live.contextSuggestions)
        XCTAssertEqual(live.draftSeconds, 90)
        XCTAssertEqual(live.proposals.first?.fromContext, true)
        XCTAssertEqual(live.proposals.first?.state, .proposed)
        XCTAssertThrowsError(try JSON.object(["proposals": [], "contextSuggestions": "true"]).decode(InitiativeProposals.self))
    }

    func testRecentResultsKeepTheOriginalScopeAndTheSeparateReviewAddress() throws {
        let call = try HandoffCall.recent(in: scope, limit: 1, resultsOnly: true)
        XCTAssertNil(call.id)
        XCTAssertEqual(call.action, "recent_assignments")
        XCTAssertEqual(call.arguments, ["limit": 1, "results_only": true])
        XCTAssertThrowsError(try HandoffCall.recent(in: scope, limit: 0, resultsOnly: false))
        let row: JSON = ["task": "root-tasks/review", "source": "draft", "revision": "r17",
                         "anchor": "paragraph-3", "state": "in_review", "review_of": .string(id)]
        let summary = try TaskHandoff.Recent.decode(.string(JSON.array([row]).text), scope: scope, limit: 1)
        XCTAssertEqual(summary.first?.reviewOf, task)
        XCTAssertEqual(summary.first?.task, TaskHandoff(scope: scope, id: "root-tasks/review"))
        XCTAssertThrowsError(try TaskHandoff.Recent.decode(.string(JSON.array([row, row]).text), scope: scope, limit: 1))
    }

    func testRepeatedSubmissionReturnsTheSameReferenceWithoutSendingOtherMaterial() throws {
        let input = TaskHandoff.Submission(scope: scope, submission: submission, agent: "scout",
                                           source: "draft-4", revision: "r17", anchor: "paragraph-2",
                                           snapshot: "Only this excerpt.")
        let call = try HandoffCall.submit(input)
        let key = JSON.string(submission.uuidString.lowercased())
        XCTAssertEqual(call.wire, [
            "person": "ada", "workspace": "studio", "id": nil, "invocation": key,
            "action": "submit_assignment",
            "arguments": ["submission": key, "who": ["agent": ["id": "scout", "person": "ada"]],
                          "independent": true, "source": "draft-4", "revision": "r17",
                          "anchor": "paragraph-2", "snapshot": "Only this excerpt."]
        ])
        XCTAssertEqual(try HandoffCall.submit(input).wire, call.wire)
        let replay: JSON = ["app": "so.tilo.tasks", "kind": "tl.so.tilo.tasks.Task", "id": .string(id)]
        let received = try call.returnedTask(replay)
        XCTAssertEqual(received, task)
        let saved = try JSONEncoder().encode(received)
        XCTAssertFalse(String(decoding: saved, as: UTF8.self).contains(input.snapshot))
        let reopened = try JSONDecoder().decode(TaskHandoff.self, from: saved)
        let read = try HandoffCall.status(reopened)
        XCTAssertEqual(read.scope, scope)
        XCTAssertEqual(read.id, id)
        XCTAssertEqual(read.action, "assignment_status")
        XCTAssertEqual(read.arguments, [:])
        XCTAssertNotEqual(read.invocation, submission)
    }

    func testReviewBindsTheOriginalItemAndCreatesADifferentTask() throws {
        let call = try HandoffCall.review(task, agent: "critic", question: "Which assumptions changed?", submission: submission)
        XCTAssertEqual(call.id, id)
        XCTAssertEqual(call.action, "request_review")
        XCTAssertEqual(call.invocation, submission)
        XCTAssertEqual(call.arguments, [
            "submission": .string(submission.uuidString.lowercased()),
            "who": ["agent": ["id": "critic", "person": "ada"]], "question": "Which assumptions changed?"
        ])
        XCTAssertThrowsError(try call.returnedTask(["app": "so.tilo.tasks", "kind": "tl.so.tilo.tasks.Task", "id": .string(id)]))
        let child = try call.returnedTask(["app": "so.tilo.tasks", "kind": "tl.so.tilo.tasks.Task", "id": "root-fjqi4yze/i02"])
        XCTAssertEqual(child.scope, scope)
        XCTAssertEqual(child.id, "root-fjqi4yze/i02")
    }

    private func reading(_ phase: String, changing: [String: JSON] = [:]) -> JSON {
        var fields: [String: JSON] = [
            "task": .string(id), "source": "draft-4", "revision": "r17", "anchor": "paragraph-2", "state": .string(phase),
            "generation": "generation-a", "run": "run-a",
            "worker": ["actor": ["member": ["agent": ["id": "scout", "person": "ada"]]]],
            "finding": nil, "question": nil, "stopped": nil
        ]
        fields.merge(changing) { _, changed in changed }
        return .string(JSON.object(fields).text)
    }

    func testQuestionAnswerAndExplicitWorkerRecoveryAreDistinct() throws {
        let question = try TaskHandoff.Status(task: task, value: reading("needs_answer", changing: ["question": "Which period?"]))
        XCTAssertEqual(question.phase, .needsAnswer)
        XCTAssertEqual(question.workerID, "scout")
        XCTAssertNil(question.finding)
        let reply = try HandoffCall.answer(question, answer: "Last quarter")
        XCTAssertEqual(reply.scope, task.scope)
        XCTAssertEqual(reply.id, id)
        XCTAssertEqual(reply.action, "answer_assignment")
        XCTAssertEqual(reply.arguments, ["generation": "generation-a", "run": "run-a", "answer": "Last quarter"])
        XCTAssertThrowsError(try HandoffCall.answer(question, answer: " "))
        XCTAssertThrowsError(try HandoffCall.recover(question, cause: "Restart"))

        let working = try TaskHandoff.Status(task: task, value: reading("working"))
        XCTAssertThrowsError(try HandoffCall.answer(working, answer: "Last quarter"))
        let recovery = try HandoffCall.recover(working, cause: "Lost the worker")
        XCTAssertEqual(recovery.action, "recover_assignment")
        XCTAssertEqual(recovery.arguments, ["generation": "generation-a", "run": "run-a", "cause": "Lost the worker"])
        let stopped = try TaskHandoff.Status(task: task, value: reading("stopped", changing: ["stopped": "The model was unavailable."]))
        XCTAssertEqual(try HandoffCall.recover(stopped, cause: "The provider is back.").action, "recover_assignment")
        XCTAssertThrowsError(try HandoffCall.recover(stopped, cause: "Go on", extraSeconds: 30))
        let timed = try TaskHandoff.Status(task: task, value: reading("stopped", changing: [
            "stopped": "Time limit", "needs_time": true, "limit_ms": 3000, "worked_ms": 3010
        ]))
        XCTAssertEqual(timed.workedMilliseconds, 3010)
        XCTAssertEqual(timed.limitMilliseconds, 3000)
        XCTAssertTrue(timed.needsTime)
        XCTAssertEqual(try HandoffCall.recover(timed, cause: "Go on", extraSeconds: 30).arguments["extra_seconds"], 30)
        XCTAssertThrowsError(try HandoffCall.recover(timed, cause: "Go on", extraSeconds: 86401))
        let unclaimed = try TaskHandoff.Status(task: task, value: reading("stopped", changing: ["run": nil]))
        XCTAssertThrowsError(try HandoffCall.recover(unclaimed, cause: "No execution to replace"))
        let ready = try TaskHandoff.Status(task: task, value: reading("in_review", changing: ["finding": "Totals match."]))
        XCTAssertEqual(ready.phase, .inReview)
        XCTAssertEqual(ready.revision, "r17")
        XCTAssertEqual(ready.finding, "Totals match.")
        XCTAssertThrowsError(try HandoffCall.recover(ready, cause: "Lost a reply"))
    }

    func testContinuingRequiresTheReviewedFindingAndPreservesItsTask() throws {
        let ready = try TaskHandoff.Status(task: task, value: reading("in_review", changing: ["finding": "First draft"]))
        let next = try HandoffCall.continueHandoff(ready, instruction: "Shorten the introduction.")
        XCTAssertEqual(next.id, task.id)
        XCTAssertEqual(next.scope, task.scope)
        XCTAssertEqual(next.action, "continue_assignment")
        XCTAssertEqual(next.arguments, ["generation": "generation-a", "run": "run-a", "instruction": "Shorten the introduction."])
        let limit = String(repeating: "x", count: 4096)
        XCTAssertNoThrow(try HandoffCall.continueHandoff(ready, instruction: limit))
        for invalid in ["", " \n", limit + "x"] {
            XCTAssertThrowsError(try HandoffCall.continueHandoff(ready, instruction: invalid))
        }
        for value in [reading("working", changing: ["finding": "Partial draft"]),
                      reading("in_review", changing: ["finding": "  "]), reading("stopped")] {
            let other = try TaskHandoff.Status(task: task, value: value)
            XCTAssertThrowsError(try HandoffCall.continueHandoff(other, instruction: "Continue."))
        }
    }

    func testInvalidScopesAddressesAndMismatchedReceiptsFailClosed() throws {
        XCTAssertThrowsError(try HandoffCall.status(.init(scope: .init(person: "", workspace: "studio"), id: id)))
        XCTAssertThrowsError(try HandoffCall.status(.init(scope: .init(person: "ada", workspace: " "), id: id)))
        for bad in ["", "Review", "tl:so.tilo.tasks:\(id)", "root-x/..", "root-x/a#remove", "root-x/a/b"] {
            XCTAssertThrowsError(try HandoffCall.status(.init(scope: scope, id: bad)))
        }
        let call = try HandoffCall.review(task, agent: "critic", question: "Check", submission: submission)
        for value: JSON in [
            ["app": "other", "kind": "tl.so.tilo.tasks.Task", "id": "root-x/item"],
            ["app": "so.tilo.tasks", "kind": "tl.so.tilo.tasks.Attempt", "id": "root-x/item"],
            ["state": "accepted", "value": nil], .null
        ] {
            XCTAssertThrowsError(try call.returnedTask(value))
        }
        for value in [reading("working", changing: ["task": "root-x/another"]),
                      reading("working", changing: ["generation": nil]),
                      reading("needs_answer", changing: ["run": nil, "question": "Which period?"]),
                      reading("needs_answer"), reading("in_review"), reading("unknown"), .null] {
            XCTAssertThrowsError(try TaskHandoff.Status(task: task, value: value))
        }
    }

    #if canImport(JavaScriptCore)
    /// Exercise the production transport with a recording device, without a web
    /// view, a live profile, a browser session or an external service.
    @MainActor
    func testAuthenticatedBridgeFollowsOneInvocationAndChecksItsScope() async throws {
        let context = try XCTUnwrap(JSContext())
        let script = #"""
        (async () => {
          const assert = (condition, message) => { if (!condition) throw new Error(message); };
          const holds = given => given === 'fixture';
          const noDevice = () => JSON.stringify({error: {code: 'unavailable'}});
          const unknown = () => JSON.stringify({error: {code: 'unknown_action'}});
          const without = value => value;
          const failure = error => ({code: error.code, reason: error.message});
          const setTimeout = resolve => resolve();
          const invoked = [], observed = [], updates = [];
          const device = {
            person: 'ada', workspace: 'studio',
            async invoke(target, args, options) {
              invoked.push({target, args, options});
              return {state: 'accepted', invocation: options.invocation};
            },
            async status(invocation) {
              observed.push(invocation);
              const next = updates.shift();
              if (next?.moved) device.workspace = 'elsewhere';
              return {invocation, state: 'unknown', ...next};
            }
          };
          \#(EngineScript.handoffTransport)
          const invocation = '49073896-b4cf-46c9-9442-18531d390412';
          const args = {submission: invocation, who: {agent: {person: 'ada', id: 'scout'}},
                        independent: true, source: 'memo', revision: 'v2', snapshot: 'Selected text'};
          const submit = {person: 'ada', workspace: 'studio', action: 'submit_assignment', id: null, arguments: args, invocation};
          const invoke = async (request, pass = 'fixture') => JSON.parse(await handoff(pass, request));
          for (const changed of [{workspace: 'other'}, {person: 'bo'}, {action: 'take_assignment'},
                                 {action: 'finish_assignment'}, {arguments: {...args, independent: false}}]) {
            assert((await invoke({...submit, ...changed})).error, 'invalid call was accepted');
          }
          assert((await invoke(submit, 'wrong')).error && invoked.length === 0, 'admission was bypassed');
          const item = 'root-tasks/i1';
          const complete = {state: 'succeeded', output: {value: {id: item}}};
          updates.push({state: 'progress'}, {state: 'unknown'}, complete);
          const received = await invoke(submit);
          assert(received.ok.value.id === item && invoked.length === 1, 'a retry made a second task');
          assert(observed.length === 3 && observed.every(id => id === invocation), 'an unrelated invocation was observed');
          assert(invoked[0].target.provider === 'so.tilo.tasks' && invoked[0].target.address.resource === 'tl:so.tilo.tasks',
                 'the provider or root changed');
          const read = {...submit, action: 'assignment_status', id: item, arguments: {}, invocation: 'another'};
          const unresolved = await invoke(read);
          assert(unresolved.ok.state === 'unknown' && unresolved.ok.value === null && invoked.length === 2,
                 'an unknown response was used or replayed');
          assert(invoked[1].target.address.resource === 'tl:so.tilo.tasks:' + item, 'the task id changed');
          updates.push({state: 'succeeded'});
          const more = {...read, action: 'continue_assignment', invocation: 'continue',
                        arguments: {generation: 'g', run: 'first', instruction: 'Shorten the introduction.'}};
          assert((await invoke(more)).ok.state === 'succeeded' &&
                 invoked[2].target.address.resource === invoked[1].target.address.resource &&
                 invoked[2].target.address.action === 'continue_assignment', 'continuation did not reach the same task');
          updates.push({...complete, invocation: 'foreign'});
          assert((await invoke(read)).error, 'an answer for another invocation was accepted');
          updates.push({state: 'failed', error: {code: 'denied'}, output: complete.output});
          const refusal = await invoke(read);
          assert(refusal.ok.state === 'failed' && refusal.ok.value === null, 'a denial returned a result');
          updates.push({state: 'cancelled'});
          assert((await invoke(read)).error.code === 'cancelled', 'cancellation was lost');
          updates.push({...complete, moved: true});
          assert((await invoke(read)).error, 'the workspace changed during a call');
        })().then(() => globalThis.bridgeResult = 'passed', error => globalThis.bridgeResult = String(error));
        """#
        context.evaluateScript(script)
        XCTAssertNil(context.exception)
        await Task.yield()
        XCTAssertEqual(context.evaluateScript("globalThis.bridgeResult")?.toString(), "passed")
    }
    #endif
}
