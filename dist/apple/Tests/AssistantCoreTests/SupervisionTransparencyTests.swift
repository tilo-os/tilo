import AssistantCore
import XCTest

final class SupervisionTransparencyTests: XCTestCase {
    func testDefaultsCauseSpendSpentDisplayLearnedAndPolicy() {
        let u = Supervision.Usage(), f = Supervision.Learned(id: "f1", text: "Prefers short replies"), s = Supervision()
        XCTAssertTrue(u.causes.isEmpty && !u.isUnknownPrice && !u.hasUnknownPrice && f.window == nil && !f.confirmed)
        XCTAssertTrue(s.mutedOffers.isEmpty && s.destinationNote == nil && s.trimmedDestinationNote == nil)

        for (kind, tok, cents, unk, label, cost) in [
            ("turn", 120_000, 45, false, "Main chat", "0.45 $"), ("event", 30_000, 100, false, "Events", "1 $"),
            ("look", 12_500, 0, true, "Look-round", "Price unknown"), ("reflection", 8_000, 12, true, "Reflection", "0.12 $ · Price unknown"),
            ("shadow", 2_000, 0, false, "Shadow", "0 $"), ("Custom check", 500, 5, false, "Custom check", "0.05 $"), ("  ", 0, 0, false, "Other", "0 $"),
        ] {
            let c = Supervision.Usage.CauseSpend(kind: kind, tokens: tok, costCents: cents, isUnknownPrice: unk)
            XCTAssertEqual(c.label, label); XCTAssertEqual(c.costText(currency: "$"), cost)
        }

        let unpriced = Supervision.Usage(messagesToday: 4, tokensToday: 18_000, spentTodayMicros: 0, causes: [.init(kind: "turn", tokens: 18_000, costCents: 0, isUnknownPrice: true)])
        let topFlag = Supervision.Usage(spentTodayMicros: 0, isUnknownPrice: true)
        let mixed = Supervision.Usage(spentTodayMicros: 450_000, causes: [.init(kind: "turn", tokens: 10_000, costCents: 45, isUnknownPrice: false), .init(kind: "look", tokens: 4_000, costCents: 0, isUnknownPrice: true)])
        let zero = Supervision.Usage(spentTodayMicros: 0)
        XCTAssertTrue(unpriced.hasUnknownPrice && unpriced.spentDisplay(formattedKnown: "0 $") == ("Price unknown", false))
        XCTAssertTrue(topFlag.hasUnknownPrice && topFlag.spentDisplay(formattedKnown: "0 $") == ("Price unknown", false))
        XCTAssertTrue(mixed.hasUnknownPrice && mixed.spentDisplay(formattedKnown: "0.45 $") == ("0.45 $", true))
        XCTAssertTrue(!zero.hasUnknownPrice && zero.spentDisplay(formattedKnown: "0 $") == ("0 $", true))

        let confirmed = Supervision.Learned(id: "plan", text: "Moving offices", window: "in 2 to 5 months · 17 Feb – 17 May", confirmed: true)
        let inferred = Supervision.Learned(id: "style", text: "Prefers bullet points", window: nil, confirmed: false)
        XCTAssertTrue(confirmed.window == "in 2 to 5 months · 17 Feb – 17 May" && confirmed.confirmed && inferred.window == nil && !inferred.confirmed)

        let restricted = Supervision(mutedOffers: ["Archive messages in Mail", "Label calendar invites"], destinationNote: "  This server only  ")
        XCTAssertTrue(restricted.mutedOffers.count == 2 && restricted.trimmedDestinationNote == "This server only")
        XCTAssertNil(Supervision(destinationNote: "   \n ").trimmedDestinationNote)
    }
}
