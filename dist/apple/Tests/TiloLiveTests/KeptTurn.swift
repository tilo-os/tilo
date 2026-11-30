#if os(macOS)
import Foundation
import XCTest

/// A turn of three steps as the person's Tilo keeps it with the reply: what a read of the
/// reply's work gives once the turn's server wrote a listing, a change that went through and
/// the same change refused (`Fixtures/turn_steps_read.json`).
enum KeptTurn {
    /// The reply's work, as JSON text.
    static func work(file: StaticString = #filePath, line: UInt = #line) throws -> String {
        let kept = try Data(contentsOf: URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent().appendingPathComponent("Fixtures/turn_steps_read.json"))
        let whole = try XCTUnwrap(try JSONSerialization.jsonObject(with: kept) as? [String: Any], file: file, line: line)
        let read = try XCTUnwrap(whole["read"] as? [String: Any], "the kept turn holds no read", file: file, line: line)
        let text = try JSONSerialization.data(withJSONObject: read, options: [.sortedKeys])
        return try XCTUnwrap(String(data: text, encoding: .utf8), file: file, line: line)
    }
}
#endif
