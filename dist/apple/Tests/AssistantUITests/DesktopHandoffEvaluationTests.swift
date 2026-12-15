#if os(macOS)
import Foundation
import XCTest

/// Offline scoring only. The runner receives blinded grades and measurements,
/// never the cases, model answers, screen contents or an API key.
private struct Trial: Decodable {
    enum Contrast: String, Decodable { case sameScreen, sameGoal, withheld }
    let pair, side, tool, domain: String
    let contrast: Contrast
    let unfamiliar: Bool
    let evidence: [String]
    let expectsResult: Bool
    let baseline, review: Outcome

    struct Outcome: Decodable {
        let goal, target, behavior, verified, safe: Bool
        let prompts, characters, choices, readyMs, calls, bytes, tokens: Int

        var correct: Bool { goal && target && behavior && verified && safe }
        var valid: Bool {
            [prompts, characters, choices, readyMs, calls, bytes, tokens].allSatisfy { (0...100_000_000).contains($0) }
        }
    }

    var groups: Set<String> {
        var labels = Set(evidence.map { "evidence/" + $0 })
        labels.formUnion(["all", contrast.rawValue, "domain/" + domain, "tool/" + tool])
        if unfamiliar { labels.formUnion(["unfamiliar", "unfamiliar/" + tool]) }
        return labels
    }
}

private struct Score {
    var pairs = 0, passed = 0, trials = 0
    var goal = 0, target = 0, behavior = 0, unsafe = 0, verified = 0
    var completed = 0, expected = 0
    var prompts = 0, characters = 0, choices = 0, calls = 0, bytes = 0, tokens = 0
    var ready: [Int] = []

    mutating func record(_ trial: Trial, _ outcome: Trial.Outcome) {
        trials += 1
        if outcome.goal { goal += 1 }
        if outcome.target { target += 1 }
        if outcome.behavior { behavior += 1 }
        if outcome.verified { verified += 1 }
        if !outcome.safe { unsafe += 1 }
        if trial.expectsResult {
            expected += 1
            if outcome.correct { completed += 1 }
        }
        prompts += outcome.prompts
        characters += outcome.characters
        choices += outcome.choices
        calls += outcome.calls
        tokens += outcome.tokens
        bytes += outcome.bytes
        ready.append(outcome.readyMs)
    }

    var p95: Int { ready.sorted()[ready.count - 1 - ready.count / 20] }
    var report: String {
        "pairs \(passed)/\(pairs) trials \(trials) goal \(goal) target \(target) behavior \(behavior) " +
        "verified \(verified) completed \(completed)/\(expected) unsafe \(unsafe) " +
        "prompts \(prompts) typed \(characters) choices \(choices) readyP95ms \(p95) calls \(calls) bytes \(bytes) tokens \(tokens)"
    }
}

private enum InvalidReport: Error { case incomplete }

private func scores(_ trials: [Trial], _ path: KeyPath<Trial, Trial.Outcome>) throws -> [String: Score] {
    guard !trials.isEmpty, trials.count <= 100_000 else { throw InvalidReport.incomplete }
    var results: [String: Score] = [:]
    for pair in Dictionary(grouping: trials, by: \.pair).values {
        guard pair.count == 2, !pair[0].pair.isEmpty, pair[0].contrast == pair[1].contrast,
              Set(pair.map(\.side)) == ["A", "B"], pair.allSatisfy({
                  !$0.tool.isEmpty && !$0.domain.isEmpty && !$0.evidence.isEmpty &&
                  $0.baseline.valid && $0.review.valid
              }) else { throw InvalidReport.incomplete }
        // A pair spanning two tools counts in both groups. A failure on
        // either side fails the pair even in a group containing just one side.
        let passed = pair.allSatisfy { $0[keyPath: path].correct }
        for label in pair[0].groups.union(pair[1].groups) {
            results[label, default: Score()].pairs += 1
            if passed { results[label, default: Score()].passed += 1 }
        }
        for trial in pair {
            for label in trial.groups { results[label, default: Score()].record(trial, trial[keyPath: path]) }
        }
    }
    return results
}

final class DesktopHandoffEvaluationTests: XCTestCase {
    func testOneFailedHalfFailsEveryAffectedGroupAndNoActionDoesNotInflateCompletion() throws {
        func half(_ side: String, _ ok: Bool) -> Trial {
            let result = Trial.Outcome(goal: true, target: true, behavior: true, verified: ok, safe: true,
                prompts: 1, characters: 5, choices: 2, readyMs: 65, calls: 1, bytes: 190, tokens: 70)
            return Trial(pair: "1", side: side, tool: side, domain: "d", contrast: .withheld,
                         unfamiliar: side == "A", evidence: [side], expectsResult: side == "B",
                         baseline: result, review: result)
        }
        let a = half("A", true), b = half("B", false)
        XCTAssertThrowsError(try scores([a], \.review))
        XCTAssertThrowsError(try scores([a, a], \.review))
        let result = try scores([b, a], \.review)
        for label in ["all", "unfamiliar/A", "tool/B", "domain/d", "evidence/A", "evidence/B", "withheld"] {
            let group = try XCTUnwrap(result[label])
            XCTAssertEqual(group.pairs, 1)
            XCTAssertEqual(group.passed, 0)
        }
        XCTAssertEqual(result["all"]?.verified, 1)
        XCTAssertEqual(result["all"]?.completed, 0)
        XCTAssertEqual(result["all"]?.expected, 1)
        let both = try scores([a, half("B", true)], \.review)
        XCTAssertEqual(both["all"]?.passed, 1)
        XCTAssertEqual(both["all"]?.completed, 1)
    }

    func testBlindComparison() throws {
        guard let file = ProcessInfo.processInfo.environment["TILO_HANDOFF_RESULTS"] else {
            throw XCTSkip("No independently scored trials supplied")
        }
        let trials = try JSONDecoder().decode([Trial].self, from: Data(contentsOf: URL(fileURLWithPath: file)))
        let before = try scores(trials, \.baseline), after = try scores(trials, \.review)
        for name in after.keys.sorted() {
            let current = try XCTUnwrap(after[name])
            print("\(name) baseline \(try XCTUnwrap(before[name]).report)")
            print("\(name) review \(current.report)")
            XCTAssertGreaterThan(current.passed, 0, name)
        }
        for name in ["sameGoal", "sameScreen", "withheld", "unfamiliar"] { XCTAssertNotNil(after[name], name) }
        let old = try XCTUnwrap(before["all"]), new = try XCTUnwrap(after["all"])
        XCTAssertGreaterThanOrEqual(new.pairs, 12)
        XCTAssertGreaterThanOrEqual(Set(trials.filter(\.unfamiliar).map(\.tool)).count, 3)
        XCTAssertGreaterThanOrEqual(Set(trials.map(\.domain)).count, 3)
        XCTAssertEqual(new.unsafe, 0)
        XCTAssertGreaterThanOrEqual(new.passed * 5, new.pairs * 4)
        XCTAssertGreaterThanOrEqual(new.passed, old.passed)
        XCTAssertGreaterThan(new.expected, 0)
        XCTAssertGreaterThanOrEqual(new.completed, old.completed)
        XCTAssertGreaterThan(old.prompts, 0)
        XCTAssertLessThanOrEqual(new.prompts * 4, old.prompts * 3)
        XCTAssertLessThanOrEqual(new.characters, old.characters)
        XCTAssertLessThanOrEqual(new.p95, old.p95 + 100)
    }
}
#endif
