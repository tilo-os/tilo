#if os(macOS)
import AssistantCore
import CommonCrypto
import Foundation
import TiloLive

/// Local iPhone/iPad backup discovery, iOS 10.2+ Keybag decryption (in-memory only), and scrubbed extraction.
public enum MacIPhoneBackup {
    public enum BackupError: LocalizedError, Sendable {
        case unreadableBackup, missingKeybag, wrongPassword, cryptoFailure(String), missingManifest
        public var errorDescription: String? {
            switch self {
            case .unreadableBackup: "Could not read this backup folder (check Full Disk Access)."
            case .missingKeybag: "This encrypted backup is missing its keybag metadata."
            case .wrongPassword: "Incorrect backup password."
            case .cryptoFailure(let msg): "Could not decrypt backup: \(msg)"
            case .missingManifest: "This backup does not contain a readable Manifest.db."
            }
        }
    }

    public struct DiscoveredBackup: Sendable {
        public var id, deviceName, productType, iosVersion: String
        public var directoryURL: URL
        public var lastBackupDate: Date?
        public var isEncrypted: Bool
        public var installedBundleIDs: [String]
    }

    public struct ExtractedData: Sendable {
        public var messages: [DeviceMessageThreadPayload] = []
        public var notes: [DeviceNotePayload] = []
        public var topDomains: [DeviceDomainVisitPayload] = []
        public var recentPages: [DeviceWebPagePayload] = []
        public var bookmarks: [DeviceBookmarkPayload] = []
        public var apps: [DeviceAppUsagePayload] = []
        public var walletSignals: [String] = []
        public var totalItemCount: Int { messages.count + notes.count + bookmarks.count + topDomains.count + apps.count + walletSignals.count }
    }

    public static func defaultBackupRoot(homeDirectory: URL = FileManager.default.homeDirectoryForCurrentUser) -> URL {
        homeDirectory.appendingPathComponent("Library/Application Support/MobileSync/Backup", isDirectory: true)
    }

    public static func discoverBackups(backupRoot: URL = defaultBackupRoot()) -> [DiscoveredBackup] {
        let fm = FileManager.default
        guard let entries = try? fm.contentsOfDirectory(at: backupRoot, includingPropertiesForKeys: [.isDirectoryKey, .contentModificationDateKey], options: [.skipsHiddenFiles]) else { return [] }
        return entries.compactMap { dir -> DiscoveredBackup? in
            let v = try? dir.resourceValues(forKeys: [.isDirectoryKey, .contentModificationDateKey])
            let mURL = dir.appendingPathComponent("Manifest.plist"), iURL = dir.appendingPathComponent("Info.plist")
            guard v?.isDirectory == true, fm.isReadableFile(atPath: mURL.path) || fm.isReadableFile(atPath: iURL.path) else { return nil }
            let m = MacIO.readPlist(mURL), i = MacIO.readPlist(iURL), ld = m?["Lockdown"] as? [String: Any]
            return DiscoveredBackup(
                id: dir.lastPathComponent,
                deviceName: MacContextScrubber.cleanText((ld?["DeviceName"] as? String) ?? (i?["Device Name"] as? String) ?? (i?["Display Name"] as? String) ?? "iOS Device", maxChars: 70),
                productType: MacContextScrubber.cleanText((i?["Product Name"] as? String) ?? (ld?["ProductType"] as? String) ?? (i?["Product Type"] as? String) ?? "", maxChars: 40),
                iosVersion: MacContextScrubber.cleanText((ld?["ProductVersion"] as? String) ?? (i?["Product Version"] as? String) ?? "", maxChars: 24),
                directoryURL: dir,
                lastBackupDate: (m?["Date"] as? Date) ?? (i?["Last Backup Date"] as? Date) ?? v?.contentModificationDate,
                isEncrypted: (m?["IsEncrypted"] as? Bool) ?? false,
                installedBundleIDs: (i?["Installed Applications"] as? [String]) ?? []
            )
        }.sorted { ($0.lastBackupDate ?? .distantPast) > ($1.lastBackupDate ?? .distantPast) }
    }

    struct Keybag {
        var salt = Data(), iter: UInt32 = 10_000, dpsl: Data?, dpic: UInt32?, classKeys: [UInt32: Data] = [:]

        static func parseAndUnlock(keybagData: Data, password: String) throws -> Keybag {
            struct Entry { var clas: UInt32 = 0, wrap: UInt32 = 0, wpky = Data() }
            var bag = Keybag(), entries: [Entry] = [], cur: Entry?, seenUUID = false, off = 0
            while off + 8 <= keybagData.count {
                guard let tag = String(data: keybagData.subdata(in: off..<(off + 4)), encoding: .ascii) else { break }
                let len = Int(MacIO.readUInt32BE(keybagData, at: off + 4)); off += 8
                guard len >= 0, off + len <= keybagData.count else { break }
                let val = keybagData.subdata(in: off..<(off + len)); off += len
                switch tag {
                case "UUID": if !seenUUID { seenUUID = true } else { if let ex = cur, ex.clas != 0 { entries.append(ex) }; cur = Entry() }
                case "SALT": if cur == nil { bag.salt = val }
                case "ITER": if cur == nil, val.count == 4 { bag.iter = MacIO.readUInt32BE(val, at: 0) }
                case "DPSL": if cur == nil { bag.dpsl = val }
                case "DPIC": if cur == nil, val.count == 4 { bag.dpic = MacIO.readUInt32BE(val, at: 0) }
                case "CLAS": if cur == nil { cur = Entry() }; if val.count == 4 { cur?.clas = MacIO.readUInt32BE(val, at: 0) }
                case "WRAP": if cur != nil, val.count == 4 { cur?.wrap = MacIO.readUInt32BE(val, at: 0) }
                case "WPKY": if cur != nil { cur?.wpky = val }
                default: break
                }
            }
            if let last = cur, last.clas != 0 { entries.append(last) }
            guard !bag.salt.isEmpty, !entries.isEmpty else { throw BackupError.missingKeybag }
            var keyMat = Data(password.utf8)
            if let dpsl = bag.dpsl, let dpic = bag.dpic, !dpsl.isEmpty, dpic > 0 {
                keyMat = try pbkdf2(password: keyMat, salt: dpsl, rounds: dpic, prf: CCPseudoRandomAlgorithm(kCCPRFHmacAlgSHA256), derivedLength: 32)
            }
            let passkey = try pbkdf2(password: keyMat, salt: bag.salt, rounds: max(1, bag.iter), prf: CCPseudoRandomAlgorithm(kCCPRFHmacAlgSHA1), derivedLength: 32)
            for e in entries where (e.wrap & 2) != 0 && e.wpky.count == 40 {
                if let u = aesKeyUnwrap(kek: passkey, wrapped: e.wpky), u.count == 32 { bag.classKeys[e.clas] = u }
            }
            guard !bag.classKeys.isEmpty else { throw BackupError.wrongPassword }
            return bag
        }

        func unwrapFileKey(protectionClass: UInt32, wrappedKey: Data) throws -> Data {
            guard let ck = classKeys[protectionClass] else { throw BackupError.cryptoFailure("Protection class \(protectionClass) key unavailable.") }
            guard let u = aesKeyUnwrap(kek: ck, wrapped: wrappedKey), u.count == 32 else { throw BackupError.cryptoFailure("File key unwrap failed.") }
            return u
        }
    }

    public static func analyzeBackup(_ backup: DiscoveredBackup, password: String?, contactsByHandle: [String: String] = [:], now: Date = Date()) throws -> ExtractedData {
        let fm = FileManager.default, manifestDBSource = backup.directoryURL.appendingPathComponent("Manifest.db")
        guard fm.isReadableFile(atPath: manifestDBSource.path) else { throw BackupError.missingManifest }
        let tempDir = fm.temporaryDirectory.appendingPathComponent("tilo-ios-bak-\(UUID().uuidString)", isDirectory: true)
        try fm.createDirectory(at: tempDir, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
        defer { try? fm.removeItem(at: tempDir) }

        var unlockedKeybag: Keybag?, manifestPath = manifestDBSource.path
        if backup.isEncrypted {
            guard let password, !password.isEmpty else { throw BackupError.wrongPassword }
            guard let md = MacIO.readPlist(backup.directoryURL.appendingPathComponent("Manifest.plist")),
                  let kbData = md["BackupKeyBag"] as? Data, let mkBlob = md["ManifestKey"] as? Data, mkBlob.count >= 44 else { throw BackupError.missingKeybag }
            let bag = try Keybag.parseAndUnlock(keybagData: kbData, password: password)
            unlockedKeybag = bag
            let fKey = try bag.unwrapFileKey(protectionClass: MacIO.readUInt32LE(mkBlob, at: 0), wrappedKey: mkBlob.subdata(in: 4..<mkBlob.count))
            let dest = tempDir.appendingPathComponent("Manifest.db")
            try decryptAES256CBC(ciphertext: try Data(contentsOf: manifestDBSource), key: fKey, expectedSize: nil).write(to: dest, options: .atomic)
            manifestPath = dest.path
        }

        struct FileEntry { var fid, dom, rel: String, blob: Data? }
        let wanted: [FileEntry] = try {
            guard let snap = SQLiteSnapshot(sourcePath: manifestPath) else { throw BackupError.missingManifest }
            defer { snap.close() }
            let sql = "SELECT fileID, domain, relativePath, file FROM Files WHERE (domain = 'HomeDomain' AND relativePath IN ('Library/SMS/sms.db', 'Library/CallHistoryDB/CallHistory.storedata', 'Library/AddressBook/AddressBook.sqlitedb', 'Library/Safari/History.db', 'Library/Safari/Bookmarks.plist', 'Library/Passes/passes23.sqlite')) OR (domain = 'AppDomainGroup-group.com.apple.notes' AND relativePath = 'NoteStore.sqlite') OR (domain = 'AppDomainGroup-group.net.whatsapp.WhatsApp.shared' AND relativePath = 'ChatStorage.sqlite')"
            return snap.queryMap(sql) { r in guard let f = r.string(0), !f.isEmpty, let d = r.string(1), let rel = r.string(2) else { return nil }; return FileEntry(fid: f, dom: d, rel: rel, blob: r.data(3)) }
        }()

        func materialize(_ pred: (FileEntry) -> Bool) -> URL? {
            guard let e = wanted.first(where: pred), e.fid.count >= 2 else { return nil }
            let cands = [backup.directoryURL.appendingPathComponent("\(e.fid.prefix(2))/\(e.fid)"), backup.directoryURL.appendingPathComponent(e.fid)]
            guard let src = cands.first(where: { fm.isReadableFile(atPath: $0.path) }) else { return nil }
            let dest = tempDir.appendingPathComponent("\(e.fid.prefix(8))-\(URL(fileURLWithPath: e.rel).lastPathComponent)")
            if let bag = unlockedKeybag {
                guard let b = e.blob, let meta = parseMBFileEncryptionMeta(b),
                      let key = try? bag.unwrapFileKey(protectionClass: meta.protectionClass, wrappedKey: meta.wrappedKey),
                      let cipher = try? Data(contentsOf: src), let plain = try? decryptAES256CBC(ciphertext: cipher, key: key, expectedSize: meta.size),
                      (try? plain.write(to: dest, options: .atomic)) != nil else { return nil }
                return dest
            }
            return (try? fm.copyItem(at: src, to: dest)) != nil ? dest : src
        }

        var lookup = contactsByHandle
        if let u = materialize({ $0.rel == "Library/AddressBook/AddressBook.sqlitedb" }) {
            for (k, v) in readIOSAddressBookLookup(dbPath: u.path) where lookup[k] == nil { lookup[k] = v }
        }
        var out = ExtractedData()
        if let u = materialize({ $0.rel == "Library/SMS/sms.db" }) {
            out.messages += MacContextScraper.collectMessages(dbPath: u.path, contactsByHandle: lookup, now: now).map {
                var c = $0; if !c.service.lowercased().contains("iphone") { c.service = c.service.isEmpty ? "iPhone Messages" : "\(c.service) (iPhone)" }; return c
            }
        }
        if let u = materialize({ $0.dom == "AppDomainGroup-group.net.whatsapp.WhatsApp.shared" }) {
            out.messages += MacContextScraper.collectWhatsAppMessages(dbPath: u.path, contactsByHandle: lookup, now: now).map { var c = $0; c.service = "WhatsApp (iPhone)"; return c }
        }
        if let u = materialize({ $0.rel == "Library/CallHistoryDB/CallHistory.storedata" }) { out.messages += collectIOSCallHistory(dbPath: u.path, contactsByHandle: lookup, now: now) }
        if let u = materialize({ $0.dom == "AppDomainGroup-group.com.apple.notes" }) { out.notes = MacContextScraper.collectNotes(dbPath: u.path) }

        var doms: [String: (count: Int, browser: String)] = [:], pages: [DeviceWebPagePayload] = [], bms: [DeviceBookmarkPayload] = []
        if let u = materialize({ $0.rel == "Library/Safari/History.db" }) { MacContextScraper.collectSafariHistory(dbPath: u.path, browser: "Safari (iPhone)", now: now, limit: 300, titleCap: 100, pageCap: 40, domainCounts: &doms, recentPages: &pages) }
        if let u = materialize({ $0.rel == "Library/Safari/Bookmarks.plist" }) { MacContextScraper.collectSafariBookmarks(plistPath: u.path, browser: "Safari (iPhone)", cap: 35, out: &bms) }
        out.topDomains = doms.sorted { $0.value.count > $1.value.count }.prefix(20).map { DeviceDomainVisitPayload(domain: $0.key, visitCount: $0.value.count, browser: $0.value.browser) }
        out.recentPages = Array(pages.prefix(20)); out.bookmarks = Array(bms.prefix(25))
        if let u = materialize({ $0.rel == "Library/Passes/passes23.sqlite" }) { out.walletSignals = MacWalletCollector.collectWalletSignals(passesDBPath: u.path, financeLocalDBPath: nil, sourceTag: "iPhone", now: now) }
        out.apps = backup.installedBundleIDs.filter { !$0.hasPrefix("com.apple.") }.prefix(40).map { bid in
            DeviceAppUsagePayload(name: MacContextScrubber.cleanText("\(bid.split(separator: ".").last.map(String.init) ?? bid) (iPhone)", maxChars: 60), bundleId: MacContextScrubber.cleanText(bid, maxChars: 80), category: "iOS App", minutes30d: 0, installed: true)
        }
        return out
    }

    static func collectIOSCallHistory(dbPath: String, contactsByHandle: [String: String], now: Date = Date()) -> [DeviceMessageThreadPayload] {
        SQLiteSnapshot.with(dbPath, default: []) { snap in
            guard snap.hasTable("ZCALLRECORD") else { return [] }
            let c = snap.tableColumns("ZCALLRECORD")
            guard c.isSuperset(of: ["zaddress", "zdate"]) else { return [] }
            struct Agg { var name, handle: String, count = 0, last = Date.distantPast, snippets: [String] = [] }
            var byH: [String: Agg] = [:]
            let sql = "SELECT COALESCE(ZADDRESS, ''), ZDATE, \(SQLiteSnapshot.col(c, "zduration", "COALESCE(ZDURATION, 0)", fallback: "0")), \(SQLiteSnapshot.col(c, "zanswered", "COALESCE(ZANSWERED, 0)", fallback: "0")), \(SQLiteSnapshot.col(c, "zoriginated", "COALESCE(ZORIGINATED, 0)", fallback: "0")), \(SQLiteSnapshot.col(c, "zname", "COALESCE(ZNAME, '')")) FROM ZCALLRECORD WHERE ZDATE >= \(MacIO.appleCutoff(now, days: 90)) ORDER BY ZDATE DESC LIMIT 200"
            snap.query(sql) { r in
                let h = r.trimmed(0); guard !h.isEmpty else { return }
                let dt = MacIO.appleDate(r.double(1)), dur = Int(r.double(2).rounded()), ans = r.int64(3) != 0, orig = r.int64(4) != 0
                let norm = MacContextScraper.normalizePhone(h), key = norm.isEmpty ? h.lowercased() : norm
                let res = contactsByHandle[h.lowercased()] ?? (norm.isEmpty ? nil : contactsByHandle[norm]) ?? r.trimmed(5)
                let lbl = orig ? (ans ? "Me: Outgoing call (\(max(1, dur / 60))m)" : "Me: Unanswered outgoing call") : (ans ? "Incoming call (\(max(1, dur / 60))m)" : "Missed call")
                var agg = byH[key] ?? Agg(name: res, handle: h)
                if agg.name.isEmpty, !res.isEmpty { agg.name = res }; agg.count += 1
                if dt > agg.last { agg.last = dt }; if agg.snippets.count < 4 { agg.snippets.append(MacIO.shortDateTag(dt) + lbl) }
                byH[key] = agg
            }
            return byH.values.sorted { $0.count != $1.count ? $0.count > $1.count : $0.last > $1.last }.prefix(15).map {
                DeviceMessageThreadPayload(contactName: MacContextScrubber.cleanText($0.name, maxChars: 80), handle: MacContextScrubber.cleanText($0.handle, maxChars: 80), service: "iPhone Call", isGroup: false, messageCount30d: $0.count, lastMessageIso: MacIO.iso($0.last), recentSnippets: $0.snippets)
            }
        }
    }

    private static func readIOSAddressBookLookup(dbPath: String) -> [String: String] {
        SQLiteSnapshot.with(dbPath, default: [:]) { snap in
            guard snap.hasTable("ABPerson"), snap.hasTable("ABMultiValue") else { return [:] }
            var out: [String: String] = [:]
            snap.query("SELECT COALESCE(p.First, ''), COALESCE(p.Last, ''), COALESCE(p.Organization, ''), COALESCE(mv.value, '') FROM ABPerson p JOIN ABMultiValue mv ON mv.record_id = p.ROWID WHERE mv.value IS NOT NULL AND LENGTH(TRIM(mv.value)) > 0 LIMIT 4000") { r in
                let joined = [r.trimmed(0), r.trimmed(1)].filter { !$0.isEmpty }.joined(separator: " ")
                let name = MacContextScrubber.cleanText(joined.isEmpty ? r.trimmed(2) : joined, maxChars: 80), val = r.trimmed(3)
                guard !name.isEmpty, !val.isEmpty else { return }
                if val.contains("@") { out[val.lowercased()] = name } else { let n = MacContextScraper.normalizePhone(val); if !n.isEmpty { out[n] = name } }
            }
            return out
        }
    }

    struct MBFileEncryptionMeta { var protectionClass: UInt32, wrappedKey: Data, size: Int? }

    static func parseMBFileEncryptionMeta(_ blob: Data) -> MBFileEncryptionMeta? {
        guard let objs = MacIO.readPlist(blob)?["$objects"] as? [Any] else { return nil }
        var pc: UInt32?, sz: Int?, kb: Data?
        for o in objs {
            if let d = o as? [String: Any] {
                if let p = d["ProtectionClass"] as? Int { pc = UInt32(p) } else if let p = d["ProtectionClass"] as? UInt32 { pc = p }
                if let s = d["Size"] as? Int { sz = s }
                if let k = d["EncryptionKey"] as? Data, k.count >= 44 { kb = k }
                if let k = d["NS.data"] as? Data, k.count == 44 { kb = k }
            } else if let raw = o as? Data, raw.count == 44, kb == nil { kb = raw }
        }
        guard let kb, kb.count >= 44 else { return nil }
        return MBFileEncryptionMeta(protectionClass: pc ?? MacIO.readUInt32LE(kb, at: 0), wrappedKey: kb.subdata(in: 4..<44), size: sz)
    }

    static func pbkdf2(password: Data, salt: Data, rounds: UInt32, prf: CCPseudoRandomAlgorithm, derivedLength: Int) throws -> Data {
        let (st, d) = MacIO.pbkdf2(password: password, salt: salt, rounds: rounds, prf: prf, length: derivedLength)
        guard st == kCCSuccess else { throw BackupError.cryptoFailure("PBKDF2 failed (status \(st)).") }
        return d
    }

    static func aesKeyUnwrap(kek: Data, wrapped: Data) -> Data? {
        guard kek.count == 32, wrapped.count >= 24, wrapped.count % 8 == 0 else { return nil }
        var outLen = wrapped.count - 8, unwrapped = Data(count: outLen)
        let st: Int32 = unwrapped.withUnsafeMutableBytes { o in kek.withUnsafeBytes { k in wrapped.withUnsafeBytes { w in
            CCSymmetricKeyUnwrap(CCWrappingAlgorithm(kCCWRAPAES), CCrfc3394_iv, CCrfc3394_ivLen, k.bindMemory(to: UInt8.self).baseAddress, kek.count, w.bindMemory(to: UInt8.self).baseAddress, wrapped.count, o.bindMemory(to: UInt8.self).baseAddress, &outLen)
        } } }
        return st == kCCSuccess ? unwrapped.prefix(outLen) : nil
    }

    static func decryptAES256CBC(ciphertext: Data, key: Data, expectedSize: Int?) throws -> Data {
        guard key.count == 32, !ciphertext.isEmpty, ciphertext.count % kCCBlockSizeAES128 == 0 else { throw BackupError.cryptoFailure("Invalid AES-CBC payload length.") }
        let zeroIV = Data(count: kCCBlockSizeAES128)
        let (ps, pp) = MacIO.aes256CBCDecrypt(ciphertext: ciphertext, key: key, iv: zeroIV, options: CCOptions(kCCOptionPKCS7Padding))
        if ps == kCCSuccess { return (expectedSize.map { $0 >= 0 && $0 < pp.count } == true) ? pp.prefix(expectedSize!) : pp }
        let (rs, rp) = MacIO.aes256CBCDecrypt(ciphertext: ciphertext, key: key, iv: zeroIV, options: 0)
        guard rs == kCCSuccess else { throw BackupError.cryptoFailure("AES-256-CBC decrypt failed (status \(rs)).") }
        return (expectedSize.map { $0 >= 0 && $0 <= rp.count } == true) ? rp.prefix(expectedSize!) : rp
    }
}
#endif
