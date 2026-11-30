import AssistantCore
@testable import AssistantUI
import XCTest

@MainActor
final class ProposedTasksTests: XCTestCase {
    private func make(proposals: [ProposedTask] = [], tasks: [AssistantTask] = [], lookNow: [ProposedTask] = []) async -> (MemorySource, AssistantModel) {
        var c = MemorySource.Content()
        c.session = .signedIn(Person(id: .init("ada"), name: "Ada", workspace: "Personal")); c.setup = .ready
        c.proposals = proposals; c.tasks = tasks; c.proposalsOnLookNow = lookNow
        let s = MemorySource(c); let m = AssistantModel(source: s, snapshots: cacheOfTheCheck())
        await m.prime(); m.start(); return (s, m)
    }

    private func prop(_ id: String, _ kind: String, _ title: String, _ why: String, issue: String? = nil) -> ProposedTask {
        ProposedTask(id: .init(id), kind: kind, title: title, why: why, issueID: issue)
    }

    func testSelectionAcceptanceDeclineColdStartAndLabels() async {
        // Selection preserves unchecked items across updates.
        let (p1, p2, p3) = (prop("p1", "inbox", "Draft replies", "Two threads."), prop("p2", "plan", "Outline priorities", "Clear morning."), prop("p3", "review", "Check PRs", "One waits."))
        let (s1, m1) = await make(proposals: [p1, p2])
        XCTAssertTrue(m1.proposals == [p1, p2] && m1.isProposalSelected(p1.id) && m1.isProposalSelected(p2.id) && m1.selectedProposalCount == 2)
        m1.toggleProposal(p2.id); XCTAssertTrue(!m1.isProposalSelected(p2.id) && m1.selectedProposalCount == 1)
        s1.setProposals([p1, p2, p3]); try? await Task.sleep(for: .milliseconds(30))
        XCTAssertTrue(m1.isProposalSelected(p1.id) && !m1.isProposalSelected(p2.id) && m1.isProposalSelected(p3.id) && m1.selectedProposalCount == 2)

        // Starting selected accepts only checked items and deduplicates waiting proposals from .upNext.
        let (q1, q2, q3) = (prop("p1", "inbox", "Summarize mail", "Three came in.", issue: "tasks.issues/issues/iss-1"),
                            prop("p2", "notes", "Tidy notes", "Two changed.", issue: "tasks.issues/issues/iss-2"),
                            prop("p3", "calendar", "Prep standup", "At 14:00.", issue: "tasks.issues/issues/iss-3"))
        let queued = [AssistantTask(id: .init("iss-1"), title: q1.title, state: .upNext), AssistantTask(id: .init("iss-2"), title: q2.title, state: .upNext),
                      AssistantTask(id: .init("iss-3"), title: q3.title, state: .upNext), AssistantTask(id: .init("manual-1"), title: "User added task", state: .upNext)]
        let (s2, m2) = await make(proposals: [q1, q2, q3], tasks: queued)
        XCTAssertTrue(m2.tasks(.upNext).map(\.id) == [.init("manual-1")] && m2.waiting == 3)
        m2.toggleProposal(q2.id); m2.startSelectedProposals(); try? await Task.sleep(for: .milliseconds(50))
        XCTAssertTrue(s2.acceptedProposalIDs == [q1.id, q3.id] && s2.declinedProposalIDs.isEmpty && m2.proposals == [q2] && !m2.isProposalSelected(q2.id))
        XCTAssertEqual(Set(m2.tasks(.inProgress).map(\.id)), [.init("iss-1"), .init("iss-3")])
        XCTAssertEqual(m2.tasks(.upNext).map(\.id), [.init("manual-1")])

        // Explicit dismiss declines proposal and removes its waiting task.
        let (s3, m3) = await make(proposals: [q1, p2], tasks: [AssistantTask(id: .init("iss-1"), title: q1.title, state: .upNext)])
        m3.declineProposal(q1.id); try? await Task.sleep(for: .milliseconds(50))
        XCTAssertTrue(s3.declinedProposalIDs == [q1.id] && m3.proposals == [p2] && !m3.isProposalSelected(q1.id) && m3.isProposalSelected(p2.id) && m3.tasks(.upNext).isEmpty)

        // Cold-start triggers lookNow and selects arrivals.
        let fresh = prop("cold-1", "morning-plan", "Set up priorities", "Start the day.")
        let (s4, m4) = await make(lookNow: [fresh])
        XCTAssertTrue(m4.proposals.isEmpty); m4.proposeTasksForToday(); try? await Task.sleep(for: .milliseconds(50))
        XCTAssertTrue(s4.lookNowRequests == 1 && m4.proposals == [fresh] && m4.isProposalSelected(fresh.id) && !m4.isRequestingProposals)

        // Start button labels.
        XCTAssertEqual(ProposedTasksCopy.startLabel(selected: 1, total: 3), "Start working on this task")
        XCTAssertEqual(ProposedTasksCopy.startLabel(selected: 3, total: 3), "Start working on these tasks")
        XCTAssertEqual(ProposedTasksCopy.startLabel(selected: 2, total: 3), "Start working on 2 tasks")
        XCTAssertEqual(ProposedTasksCopy.startLabel(selected: 0, total: 3), "Start working on these tasks")
    }
}
