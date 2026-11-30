#if os(macOS)
import CommonCrypto
import Compression
import Foundation
import SQLite3

/// Safe read-only SQLite snapshot reader: copies db (+ `-wal`/`-shm`) into an ephemeral `0700` temp dir.
public final class SQLiteSnapshot {
    private var db: OpaquePointer?
    private let tempDir: URL

    public init?(sourcePath: String) {
        let fm = FileManager.default
        guard fm.isReadableFile(atPath: sourcePath) else { return nil }
        let dir = fm.temporaryDirectory.appendingPathComponent("tilo-ctx-\(UUID().uuidString)", isDirectory: true)
        do {
            try fm.createDirectory(at: dir, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
            let dest = dir.appendingPathComponent(URL(fileURLWithPath: sourcePath).lastPathComponent)
            try fm.copyItem(atPath: sourcePath, toPath: dest.path)
            for s in ["-wal", "-shm"] where fm.isReadableFile(atPath: sourcePath + s) { try? fm.copyItem(atPath: sourcePath + s, toPath: dest.path + s) }
            var handle: OpaquePointer?
            guard sqlite3_open_v2(dest.path, &handle, SQLITE_OPEN_READONLY | SQLITE_OPEN_NOMUTEX, nil) == SQLITE_OK else {
                if let handle { sqlite3_close(handle) }
                try? fm.removeItem(at: dir); return nil
            }
            self.db = handle; self.tempDir = dir
        } catch { try? fm.removeItem(at: dir); return nil }
    }

    deinit { close() }

    public func close() {
        if let db { sqlite3_close(db); self.db = nil }
        try? FileManager.default.removeItem(at: tempDir)
    }

    public func query(_ sql: String, visit: (SQLiteRow) -> Void) {
        guard let db else { return }
        var stmt: OpaquePointer?
        guard sqlite3_prepare_v2(db, sql, -1, &stmt, nil) == SQLITE_OK, let stmt else { return }
        defer { sqlite3_finalize(stmt) }
        let row = SQLiteRow(stmt: stmt)
        while sqlite3_step(stmt) == SQLITE_ROW { visit(row) }
    }

    public func hasTable(_ name: String) -> Bool {
        let safe = name.filter { $0.isLetter || $0.isNumber || $0 == "_" }
        guard !safe.isEmpty else { return false }
        var found = false
        query("SELECT 1 FROM sqlite_master WHERE type IN ('table', 'view') AND lower(name) = lower('\(safe)') LIMIT 1") { _ in found = true }
        return found
    }

    public func tableColumns(_ table: String) -> Set<String> {
        let safe = table.filter { $0.isLetter || $0.isNumber || $0 == "_" }
        guard !safe.isEmpty else { return [] }
        var cols: Set<String> = []
        query("PRAGMA table_info(\(safe))") { if let c = $0.string(1)?.lowercased(), !c.isEmpty { cols.insert(c) } }
        return cols
    }

    static func with<T>(_ path: String, default fallback: T, _ body: (SQLiteSnapshot) -> T) -> T {
        guard let snap = SQLiteSnapshot(sourcePath: path) else { return fallback }
        defer { snap.close() }
        return body(snap)
    }
    static func with(_ path: String, _ body: (SQLiteSnapshot) -> Void) {
        guard let snap = SQLiteSnapshot(sourcePath: path) else { return }
        defer { snap.close() }
        body(snap)
    }
    func queryMap<T>(_ sql: String, _ map: (SQLiteRow) -> T?) -> [T] {
        var out: [T] = []; query(sql) { if let x = map($0) { out.append(x) } }; return out
    }
    static func col(_ c: Set<String>, _ k: String, _ expr: String, fallback: String = "''") -> String { c.contains(k) ? expr : fallback }
    static func clause(_ c: Set<String>, _ k: String, _ sql: String) -> String { c.contains(k) ? sql : "" }
}

public struct SQLiteRow {
    private let stmt: OpaquePointer
    fileprivate init(stmt: OpaquePointer) { self.stmt = stmt }

    public func string(_ index: Int32) -> String? {
        guard sqlite3_column_type(stmt, index) != SQLITE_NULL, let ptr = sqlite3_column_text(stmt, index) else { return nil }
        return String(cString: ptr)
    }
    public func int64(_ index: Int32) -> Int64 { sqlite3_column_int64(stmt, index) }
    public func double(_ index: Int32) -> Double { sqlite3_column_double(stmt, index) }
    public func data(_ index: Int32) -> Data? {
        guard sqlite3_column_type(stmt, index) != SQLITE_NULL, let ptr = sqlite3_column_blob(stmt, index) else { return nil }
        let n = Int(sqlite3_column_bytes(stmt, index))
        return n > 0 ? Data(bytes: ptr, count: n) : nil
    }
    func trimmed(_ i: Int32) -> String { (string(i) ?? "").trimmingCharacters(in: .whitespacesAndNewlines) }
    func clean(_ i: Int32, maxChars: Int = 120) -> String { MacContextScrubber.cleanText(string(i) ?? "", maxChars: maxChars) }
}

public enum AppleBinaryDecoders {
    public static func decodeMessagesAttributedBody(_ data: Data) -> String? {
        guard !data.isEmpty else { return nil }
        if let range = data.range(of: Data("NSString".utf8)) {
            var idx = range.upperBound
            let scanEnd = min(data.endIndex, idx + 16)
            while idx < scanEnd && data[idx] != 0x2B { idx += 1 }
            if idx < scanEnd, data[idx] == 0x2B,
               let (len, start) = readTypedStreamLength(data, at: idx + 1), len > 0, start + len <= data.endIndex,
               let s = String(data: data[start..<(start + len)], encoding: .utf8)?.trimmingCharacters(in: .whitespacesAndNewlines), !s.isEmpty {
                return s
            }
        }
        if let attr = try? NSKeyedUnarchiver.unarchivedObject(ofClass: NSAttributedString.self, from: data) {
            let plain = attr.string.trimmingCharacters(in: .whitespacesAndNewlines)
            if !plain.isEmpty { return plain }
        }
        return nil
    }

    private static func readTypedStreamLength(_ data: Data, at i: Int) -> (Int, Int)? {
        guard i < data.endIndex else { return nil }
        let b = data[i], off = i - data.startIndex
        if b < 0x80 { return (Int(b), i + 1) }
        if b == 0x81, i + 2 < data.endIndex { return (Int(MacIO.readUInt16LE(data, at: off + 1)), i + 3) }
        if b == 0x82, i + 4 < data.endIndex { return (Int(MacIO.readUInt32LE(data, at: off + 1)), i + 5) }
        return nil
    }

    public static func decodeAppleNoteBody(_ data: Data) -> String? {
        let payload = gunzip(data) ?? data
        guard !payload.isEmpty, let doc = findField(payload, number: 2) else { return nil }
        if let note = findField(doc, number: 3), let raw = findField(note, number: 2),
           let s = String(data: raw, encoding: .utf8)?.trimmingCharacters(in: .whitespacesAndNewlines), !s.isEmpty { return s }
        if let raw = findField(doc, number: 3), let s = String(data: raw, encoding: .utf8) {
            let sc = s.unicodeScalars, ctrl = sc.filter { $0.value < 0x20 && $0 != "\n" && $0 != "\r" && $0 != "\t" }.count
            let clean = s.trimmingCharacters(in: .whitespacesAndNewlines)
            if !clean.isEmpty, !sc.isEmpty, ctrl * 10 < sc.count { return clean }
        }
        return nil
    }

    public static func gunzip(_ data: Data) -> Data? {
        guard data.count > 18, data[0] == 0x1F, data[1] == 0x8B, data[2] == 0x08 else { return nil }
        let flags = data[3]; var off = 10
        if (flags & 0x04) != 0 { guard off + 2 <= data.count else { return nil }; off += 2 + Int(MacIO.readUInt16LE(data, at: off)) }
        for bit: UInt8 in [0x08, 0x10] where (flags & bit) != 0 { while off < data.count && data[off] != 0 { off += 1 }; off += 1 }
        if (flags & 0x02) != 0 { off += 2 }
        guard off < data.count - 8 else { return nil }
        let deflated = data[off..<(data.count - 8)]
        return MacIO.decompress(deflated, algorithm: COMPRESSION_ZLIB, capacity: min(max(deflated.count * 12, 16 * 1024), 512 * 1024))
    }

    private static func findField(_ data: Data, number target: UInt64) -> Data? {
        var idx = 0
        while idx < data.count, let (tag, next) = readVarint(data, at: idx) {
            idx = next
            switch tag & 0x07 {
            case 0: guard let (_, n) = readVarint(data, at: idx) else { return nil }; idx = n
            case 1: idx += 8
            case 2:
                guard let (len, s) = readVarint(data, at: idx), s + Int(len) <= data.count else { return nil }
                if (tag >> 3) == target { return Data(data[s..<(s + Int(len))]) }
                idx = s + Int(len)
            case 5: idx += 4
            default: return nil
            }
        }
        return nil
    }

    private static func readVarint(_ data: Data, at start: Int) -> (UInt64, Int)? {
        var res: UInt64 = 0, shift: UInt64 = 0, idx = start
        while idx < data.count && shift < 64 {
            let b = data[idx]; idx += 1; res |= UInt64(b & 0x7F) << shift
            if (b & 0x80) == 0 { return (res, idx) }
            shift += 7
        }
        return nil
    }
}

/// Shared internal helpers for dates, binary/JSON/plist I/O, compression, crypto, and subprocesses.
enum MacIO {
    static let appleEpoch: TimeInterval = 978_307_200
    static let chromeEpoch: Double = 11_644_473_600
    static func iso(_ d: Date) -> String { d.ISO8601Format() }
    static func dayISO(_ d: Date) -> String { String(d.ISO8601Format().prefix(10)) }
    static func appleDate(_ s: Double) -> Date { Date(timeIntervalSince1970: s + appleEpoch) }
    static func appleCutoff(_ now: Date, days: Double) -> Double { now.timeIntervalSince1970 - appleEpoch - days * 86_400 }
    static func urlKey(_ raw: String) -> String { raw.lowercased().trimmingCharacters(in: CharacterSet(charactersIn: "/")) }
    static func unquote(_ s: Substring) -> String { s.trimmingCharacters(in: .whitespaces).trimmingCharacters(in: CharacterSet(charactersIn: "\"'")) }

    static func shortDateTag(_ date: Date?) -> String {
        guard let date else { return "" }
        let c = Calendar.current.dateComponents([.month, .day], from: date)
        return (c.month != nil && c.day != nil) ? String(format: "[%02d-%02d] ", c.month!, c.day!) : ""
    }

    static func isSensitiveFileName(_ name: String) -> Bool {
        let low = name.lowercased()
        return ["secret", "password", "credential", "token", "apikey", "api_key"].contains(where: low.contains) || low.hasSuffix(".key") || low.hasSuffix(".pem")
    }

    static func readJSON(_ url: URL, maxBytes: Int = 16 * 1024 * 1024) -> [String: Any]? {
        guard let d = try? Data(contentsOf: url), d.count <= maxBytes else { return nil }
        return try? JSONSerialization.jsonObject(with: d) as? [String: Any]
    }
    static func readPlist(_ url: URL) -> [String: Any]? { (try? Data(contentsOf: url)).flatMap(readPlist) }
    static func readPlist(_ data: Data) -> [String: Any]? { try? PropertyListSerialization.propertyList(from: data, format: nil) as? [String: Any] }

    static func readBoundedUTF8(_ url: URL, maxBytes: Int = 128 * 1024) -> String? {
        guard FileManager.default.isReadableFile(atPath: url.path),
              let sz = try? url.resourceValues(forKeys: [.fileSizeKey]).fileSize, sz > 0, sz <= maxBytes else { return nil }
        return try? String(contentsOf: url, encoding: .utf8)
    }

    static func recentFiles(
        in dir: URL, exts: Set<String>, cutoff: Date? = nil, minBytes: Int = 1, maxBytes: Int = 256 * 1024, skipSensitive: Bool = false
    ) -> [(date: Date, url: URL)] {
        guard let items = try? FileManager.default.contentsOfDirectory(
            at: dir, includingPropertiesForKeys: [.contentModificationDateKey, .fileSizeKey], options: [.skipsHiddenFiles]
        ) else { return [] }
        return items.compactMap { f -> (Date, URL)? in
            guard exts.contains(f.pathExtension.lowercased()), !skipSensitive || !isSensitiveFileName(f.lastPathComponent),
                  let v = try? f.resourceValues(forKeys: [.contentModificationDateKey, .fileSizeKey]),
                  let mod = v.contentModificationDate, cutoff == nil || mod >= cutoff!,
                  let sz = v.fileSize, sz >= minBytes, sz <= maxBytes else { return nil }
            return (mod, f)
        }.sorted { $0.0 > $1.0 }
    }

    static func readUInt16LE(_ d: Data, at o: Int) -> UInt16 { let i = d.startIndex + o; return UInt16(d[i]) | (UInt16(d[i + 1]) << 8) }
    static func readUInt32LE(_ d: Data, at o: Int) -> UInt32 {
        let i = d.startIndex + o
        return UInt32(d[i]) | (UInt32(d[i + 1]) << 8) | (UInt32(d[i + 2]) << 16) | (UInt32(d[i + 3]) << 24)
    }
    static func readUInt32BE(_ d: Data, at o: Int) -> UInt32 {
        let i = d.startIndex + o
        return (UInt32(d[i]) << 24) | (UInt32(d[i + 1]) << 16) | (UInt32(d[i + 2]) << 8) | UInt32(d[i + 3])
    }

    static func decompress(_ slice: Data, algorithm: compression_algorithm, capacity: Int) -> Data? {
        guard !slice.isEmpty, capacity > 0 else { return nil }
        return slice.withUnsafeBytes { raw in
            guard let src = raw.bindMemory(to: UInt8.self).baseAddress else { return nil }
            let dst = UnsafeMutablePointer<UInt8>.allocate(capacity: capacity); defer { dst.deallocate() }
            let n = compression_decode_buffer(dst, capacity, src, slice.count, nil, algorithm)
            return n > 0 ? Data(bytes: dst, count: n) : nil
        }
    }

    static func pbkdf2(password: Data, salt: Data, rounds: UInt32, prf: CCPseudoRandomAlgorithm, length: Int) -> (Int32, Data) {
        var derived = Data(count: length)
        let st: Int32 = derived.withUnsafeMutableBytes { o in salt.withUnsafeBytes { s in password.withUnsafeBytes { p in
            CCKeyDerivationPBKDF(CCPBKDFAlgorithm(kCCPBKDF2), p.bindMemory(to: Int8.self).baseAddress, password.count,
                                 s.bindMemory(to: UInt8.self).baseAddress, salt.count, prf, rounds, o.bindMemory(to: UInt8.self).baseAddress, length)
        } } }
        return (st, derived)
    }

    static func aes256CBCDecrypt(ciphertext: Data, key: Data, iv: Data, options: CCOptions) -> (CCCryptorStatus, Data) {
        var out = Data(count: ciphertext.count + kCCBlockSizeAES128), moved = 0
        let st: CCCryptorStatus = out.withUnsafeMutableBytes { o in ciphertext.withUnsafeBytes { c in key.withUnsafeBytes { k in iv.withUnsafeBytes { v in
            CCCrypt(CCOperation(kCCDecrypt), CCAlgorithm(kCCAlgorithmAES), options, k.baseAddress, key.count, v.baseAddress, c.baseAddress, ciphertext.count, o.baseAddress, o.count, &moved)
        } } } }
        if st == kCCSuccess { out.count = moved }
        return (st, out)
    }

    static func runProcess(_ executable: String, args: [String], env: [String: String]? = nil, timeout: TimeInterval? = nil) -> (status: Int32, data: Data)? {
        let p = Process(); p.executableURL = URL(fileURLWithPath: executable); p.arguments = args
        if let env { p.environment = env }
        let out = Pipe(); p.standardOutput = out; p.standardError = Pipe()
        do { try p.run() } catch { return nil }
        if let timeout {
            let deadline = Date().addingTimeInterval(timeout)
            while p.isRunning && Date() < deadline { Thread.sleep(forTimeInterval: 0.02) }
            if p.isRunning { p.terminate(); return nil }
            return (p.terminationStatus, out.fileHandleForReading.readDataToEndOfFile())
        }
        let data = out.fileHandleForReading.readDataToEndOfFile()
        p.waitUntilExit()
        return (p.terminationStatus, data)
    }

    static func matchLabel(_ raw: String, map: [(needle: String, label: String)], fallback: String) -> String {
        let low = raw.lowercased()
        return map.first(where: { low.contains($0.needle) })?.label ?? fallback
    }
}
#endif
