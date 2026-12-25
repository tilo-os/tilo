#if os(macOS)
import AssistantCore
@testable import AssistantMacContext
import CommonCrypto
import Compression
import CryptoKit
import Foundation
import ShellCore
import SQLite3
@testable import TiloLive
import XCTest

final class MacContextTests: XCTestCase {
    func testScrubberDropsOTPsAndRedactsSecretsAndURLQueries() {
        for otp in ["Your verification code is 492817", "G-829104", "Use code 9921 to log in", "Dein Bestätigungscode lautet 123456"] {
            XCTAssertTrue(MacContextScrubber.looksLikeOTPOrAuthAlert(otp))
        }
        XCTAssertNil(MacContextScrubber.cleanMessageSnippet("Your Apple ID verification code is 842190"))
        XCTAssertFalse(MacContextScrubber.looksLikeOTPOrAuthAlert("Dinner at 7pm with Sarah on Friday"))
        let cleaned = MacContextScrubber.cleanText("Here is my key sk-ant-api03-abcdefghijklmnopqrstuv and Bearer eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.abc1234567890")
        XCTAssertFalse(cleaned.contains("sk-ant-")); XCTAssertFalse(cleaned.contains("eyJhbGciOiJIUzI1NiJ9")); XCTAssertTrue(cleaned.contains("[redacted]"))
        let gh = MacContextScrubber.sanitizeURL("https://user:pass@www.github.com/tilo-os/tilo?token=secret123#frag")
        XCTAssertEqual(gh?.domain, "github.com"); XCTAssertEqual(gh?.path, "/tilo-os/tilo")
        let oauth = MacContextScrubber.sanitizeURL("https://accounts.google.com/oauth2/callback?code=abc")
        XCTAssertEqual(oauth?.domain, "accounts.google.com"); XCTAssertEqual(oauth?.path, "")
        XCTAssertNil(MacContextScrubber.sanitizeURL("http://localhost:3000/secret"))
    }

    func testMessagesCollectorReadsPlainTextAttributedBodyGroupSendersAndWhatsApp() throws {
        try withTempDir { dir in
            let nowNano = Int64((Date().timeIntervalSince1970 - 978_307_200 - 3600) * 1_000_000_000)
            let dbURL = dir.appendingPathComponent("chat.db")
            try writeSQLite(dbURL, sql: "CREATE TABLE chat (ROWID INTEGER PRIMARY KEY, chat_identifier TEXT, display_name TEXT, service_name TEXT, style INTEGER); CREATE TABLE message (ROWID INTEGER PRIMARY KEY, text TEXT, attributedBody BLOB, is_from_me INTEGER, date INTEGER); CREATE TABLE chat_message_join (chat_id INTEGER, message_id INTEGER); INSERT INTO chat VALUES (1, '+15551234567', '', 'iMessage', 45), (2, '22000', '', 'SMS', 45); INSERT INTO message VALUES (1, 'Hey! Are we still on for Berlin product review?', NULL, 0, \(nowNano)), (2, 'Your verification code is 991204', NULL, 0, \(nowNano + 10)); INSERT INTO chat_message_join VALUES (1, 1), (2, 2);") { db in
                let phrase = "Sending over the Q4 launch deck now"
                var blob = Data("streamtyped\u{00}\u{01}NSString\u{01}\u{94}\u{84}\u{01}+".utf8)
                blob.append(UInt8(phrase.utf8.count)); blob.append(contentsOf: phrase.utf8)
                self.bindInsert(db, "INSERT INTO message VALUES (3, NULL, ?, 1, \(nowNano + 20))", blobs: [(1, blob)])
                self.exec(db, "INSERT INTO chat_message_join VALUES (1, 3);")
            }
            let threads = MacContextScraper.collectMessages(dbPath: dbURL.path, contactsByHandle: ["5551234567": "Elena Rostova"])
            XCTAssertEqual(threads.count, 1); XCTAssertEqual(threads[0].contactName, "Elena Rostova"); XCTAssertEqual(threads[0].recentSnippets.count, 2)
            XCTAssertTrue(threads[0].recentSnippets.contains { $0.contains("Q4 launch deck") } && threads[0].recentSnippets.contains { $0.contains("Berlin product review") })

            let groupURL = dir.appendingPathComponent("group.db")
            try writeSQLite(groupURL, sql: "CREATE TABLE handle (ROWID INTEGER PRIMARY KEY, id TEXT); CREATE TABLE chat (ROWID INTEGER PRIMARY KEY, chat_identifier TEXT, display_name TEXT, service_name TEXT, style INTEGER); CREATE TABLE message (ROWID INTEGER PRIMARY KEY, text TEXT, attributedBody BLOB, is_from_me INTEGER, date INTEGER, handle_id INTEGER, associated_message_type INTEGER); CREATE TABLE chat_message_join (chat_id INTEGER, message_id INTEGER); INSERT INTO handle VALUES (1, '+491701112222'), (2, '+491703334444'); INSERT INTO chat VALUES (1, 'chat123', 'Familie', 'iMessage', 43); INSERT INTO message VALUES (1, 'Can you book the train tickets?', NULL, 0, \(nowNano), 1, 0), (2, 'Liked \"Can you book...\"', NULL, 0, \(nowNano + 10), 2, 2000), (3, 'Already booked for Friday!', NULL, 1, \(nowNano + 20), 0, 0); INSERT INTO chat_message_join VALUES (1, 1), (1, 2), (1, 3);")
            let lookup = ["1701112222": "Sabine", "1703334444": "Friedrich"]
            let im = MacContextScraper.collectMessages(dbPath: groupURL.path, contactsByHandle: lookup)
            XCTAssertEqual(im.count, 1); XCTAssertTrue(im[0].isGroup); XCTAssertEqual(im[0].recentSnippets.count, 2)
            XCTAssertTrue(im[0].recentSnippets.contains { $0.contains("Sabine: Can you book the train tickets?") } && im[0].recentSnippets.contains { $0.contains("Me: Already booked for Friday!") })

            let waURL = dir.appendingPathComponent("ChatStorage.sqlite"), nowSec = Date().timeIntervalSince1970 - 978_307_200 - 900
            try writeSQLite(waURL, sql: "CREATE TABLE ZWACHATSESSION (Z_PK INTEGER PRIMARY KEY, ZCONTACTJID TEXT, ZPARTNERNAME TEXT, ZSESSIONTYPE INTEGER, ZLASTMESSAGEDATE REAL); CREATE TABLE ZWAGROUPMEMBER (Z_PK INTEGER PRIMARY KEY, ZCONTACTNAME TEXT, ZMEMBERJID TEXT); CREATE TABLE ZWAMESSAGE (Z_PK INTEGER PRIMARY KEY, ZCHATSESSION INTEGER, ZTEXT TEXT, ZISFROMME INTEGER, ZMESSAGEDATE REAL, ZPUSHNAME TEXT, ZFROMJID TEXT, ZGROUPMEMBER INTEGER); INSERT INTO ZWACHATSESSION VALUES (1, '120363001@g.us', 'Founders Sync', 1, \(nowSec)), (2, 'status@broadcast', 'Status', 0, \(nowSec)); INSERT INTO ZWAGROUPMEMBER VALUES (10, 'Lukas', '491709998888@s.whatsapp.net'); INSERT INTO ZWAMESSAGE VALUES (1, 1, 'Did we send the investor update yet?', 0, \(nowSec), 'Lukas', '491709998888@s.whatsapp.net', 10), (2, 2, 'Ignore status broadcast', 0, \(nowSec), '', '', NULL);")
            let wa = MacContextScraper.collectWhatsAppMessages(dbPath: waURL.path, contactsByHandle: lookup)
            XCTAssertEqual(wa.count, 1); XCTAssertEqual(wa[0].service, "WhatsApp"); XCTAssertEqual(wa[0].contactName, "Founders Sync")
            XCTAssertTrue(wa[0].recentSnippets.first?.contains("Lukas: Did we send the investor update yet?") == true)
        }
    }

    func testIPhoneBackupDiscoveryAndEncryptedKeybagDecryption() throws {
        try withTempDir { root in
            let backupDir = root.appendingPathComponent("00008130-TESTBACKUP", isDirectory: true), password = "iphone-backup-secret"
            let salt = Data((1...20).map(UInt8.init)), dpsl = Data((41...60).map(UInt8.init))
            let iter: UInt32 = 1000, dpic: UInt32 = 1000, pClass: UInt32 = 3
            let passkey = try testPBKDF2(try testPBKDF2(Data(password.utf8), salt: dpsl, rounds: dpic, sha256: true), salt: salt, rounds: iter, sha256: false)
            let classKey = Data((100..<132).map(UInt8.init)), wrappedClassKey = try XCTUnwrap(testAESKeyWrap(kek: passkey, key: classKey))
            var keybag = Data()
            func tlv(_ t: String, _ v: Data) { keybag.append(Data(t.utf8) + be32(UInt32(v.count)) + v) }
            tlv("VERS", be32(3)); tlv("UUID", Data(repeating: 0xAA, count: 16)); tlv("SALT", salt); tlv("ITER", be32(iter))
            tlv("DPSL", dpsl); tlv("DPIC", be32(dpic)); tlv("UUID", Data(repeating: 0xBB, count: 16)); tlv("CLAS", be32(pClass)); tlv("WRAP", be32(2)); tlv("WPKY", wrappedClassKey)

            let nowNano = Int64((Date().timeIntervalSince1970 - 978_307_200 - 600) * 1_000_000_000), nowSec = Date().timeIntervalSince1970 - 978_307_200 - 1200
            let smsURL = root.appendingPathComponent("s.db"), callURL = root.appendingPathComponent("c.db")
            try writeSQLite(smsURL, sql: "CREATE TABLE chat (ROWID INTEGER PRIMARY KEY, chat_identifier TEXT, display_name TEXT, service_name TEXT, style INTEGER); CREATE TABLE message (ROWID INTEGER PRIMARY KEY, text TEXT, attributedBody BLOB, is_from_me INTEGER, date INTEGER); CREATE TABLE chat_message_join (chat_id INTEGER, message_id INTEGER); INSERT INTO chat VALUES (1, '+491705551234', '', 'iMessage', 45); INSERT INTO message VALUES (1, 'Did you confirm the hotel in Munich?', NULL, 0, \(nowNano)), (2, 'Your verification code is 774411', NULL, 0, \(nowNano + 10)); INSERT INTO chat_message_join VALUES (1, 1), (1, 2);")
            try writeSQLite(callURL, sql: "CREATE TABLE ZCALLRECORD (ZADDRESS TEXT, ZDATE REAL, ZDURATION REAL, ZANSWERED INTEGER, ZORIGINATED INTEGER, ZNAME TEXT); INSERT INTO ZCALLRECORD VALUES ('+491705559999', \(nowSec), 0, 0, 0, 'Dr. Weber');")
            let smsPlain = try Data(contentsOf: smsURL), callPlain = try Data(contentsOf: callURL)
            let smsID = "3d0d7e5fb2ce288813306e4d4636395e047a3d28", callID = "5a4935c78a5255723f707230a451d79c540d2741"
            let smsKey = Data((10..<42).map(UInt8.init)), callKey = Data((50..<82).map(UInt8.init))
            try writeData(try testAESCBCEncrypt(smsPlain, key: smsKey), to: backupDir.appendingPathComponent("3d/\(smsID)"))
            try writeData(try testAESCBCEncrypt(callPlain, key: callKey), to: backupDir.appendingPathComponent("5a/\(callID)"))

            func mbBlob(_ key: Data, _ size: Int) throws -> Data {
                let w = try XCTUnwrap(testAESKeyWrap(kek: classKey, key: key))
                return try PropertyListSerialization.data(fromPropertyList: ["$objects": ["$null", ["ProtectionClass": Int(pClass), "Size": size], ["NS.data": le32(pClass) + w]]], format: .binary, options: 0)
            }
            let manifestURL = root.appendingPathComponent("m.db")
            try writeSQLite(manifestURL, sql: "CREATE TABLE Files (fileID TEXT, domain TEXT, relativePath TEXT, flags INTEGER, file BLOB);") { db in
                for (fid, rel, blob) in [(smsID, "Library/SMS/sms.db", try mbBlob(smsKey, smsPlain.count)), (callID, "Library/CallHistoryDB/CallHistory.storedata", try mbBlob(callKey, callPlain.count))] {
                    self.bindInsert(db, "INSERT INTO Files VALUES (?, ?, ?, 1, ?)", texts: [(1, fid), (2, "HomeDomain"), (3, rel)], blobs: [(4, blob)])
                }
            }
            let mKey = Data((70..<102).map(UInt8.init)), mWrapped = try XCTUnwrap(testAESKeyWrap(kek: classKey, key: mKey))
            try writeData(try testAESCBCEncrypt(try Data(contentsOf: manifestURL), key: mKey), to: backupDir.appendingPathComponent("Manifest.db"))
            try writePlist(["IsEncrypted": true, "Date": Date(), "BackupKeyBag": keybag, "ManifestKey": le32(pClass) + mWrapped, "Lockdown": ["DeviceName": "Ada's iPhone", "ProductType": "iPhone17,1", "ProductVersion": "19.2"]], format: .binary, to: backupDir.appendingPathComponent("Manifest.plist"))
            try writePlist(["Device Name": "Ada's iPhone", "Product Name": "iPhone 16 Pro", "Installed Applications": ["com.apple.mobilesafari", "net.whatsapp.WhatsApp", "com.linear.ios"]], format: .xml, to: backupDir.appendingPathComponent("Info.plist"))

            let discovered = MacIPhoneBackup.discoverBackups(backupRoot: root)
            XCTAssertEqual(discovered.count, 1); XCTAssertEqual(discovered[0].deviceName, "Ada's iPhone"); XCTAssertEqual(discovered[0].iosVersion, "19.2"); XCTAssertTrue(discovered[0].isEncrypted)
            XCTAssertThrowsError(try MacIPhoneBackup.analyzeBackup(discovered[0], password: "wrong-password"))
            let extracted = try MacIPhoneBackup.analyzeBackup(discovered[0], password: password, contactsByHandle: ["1705551234": "Sabine"])
            XCTAssertTrue(extracted.messages.contains { $0.contactName == "Sabine" && $0.recentSnippets.contains { $0.contains("hotel in Munich") } })
            XCTAssertFalse(extracted.messages.flatMap(\.recentSnippets).contains { $0.contains("774411") })
            XCTAssertTrue(extracted.messages.contains { $0.service == "iPhone Call" && $0.contactName == "Dr. Weber" && $0.recentSnippets.contains { $0.contains("Missed call") } })
            XCTAssertEqual(extracted.apps.count, 2)
        }
    }

    @MainActor
    func testDirectAppleNoteAndLegacyRowsMatchTheSignedTransfer() async throws {
        let date = try Date("2026-01-05T12:00:00Z", strategy: .iso8601)
        let modified = date.timeIntervalSinceReferenceDate
        let text = "Proof sheets are stored in the violet drawer."
        var direct, legacy: DeviceNotePayload?
        try withTempDir { home in
            let db = home.appendingPathComponent("NoteStore.sqlite")
            try writeSQLite(db, sql: """
                CREATE TABLE ZICCLOUDSYNCINGOBJECT (Z_PK INTEGER PRIMARY KEY, ZTITLE1 TEXT, ZTITLE2 TEXT, ZFOLDER INTEGER,
                    ZNOTEDATA INTEGER, ZMODIFICATIONDATE1 REAL, ZSNIPPET TEXT, ZMARKEDFORDELETION INTEGER, ZISPASSWORDPROTECTED INTEGER);
                CREATE TABLE ZICNOTEDATA (Z_PK INTEGER PRIMARY KEY, ZDATA BLOB);
                INSERT INTO ZICCLOUDSYNCINGOBJECT VALUES
                    (10, NULL, 'Studio', NULL, NULL, 0, NULL, 0, 0),
                    (1, 'Workshop', NULL, 10, NULL, \(modified), '\(text)', 0, 0),
                    (2, 'Locked', NULL, 10, NULL, \(modified), '\(text)', 0, 1),
                    (3, 'Removed', NULL, 10, NULL, \(modified), '\(text)', 1, 0),
                    (4, 'Undated', NULL, 10, NULL, NULL, '\(text)', 0, 0),
                    (5, 'Unknown lock', NULL, 10, NULL, \(modified), '\(text)', 0, NULL),
                    (6, 'Future', NULL, 10, NULL, \(modified + 1), '\(text)', 0, 0);
                """)
            let notes = MacContextScraper.collectNotes(dbPath: db.path, directScanAt: date)
            XCTAssertEqual(Set(notes.map(\.title)), ["Workshop", "Undated", "Unknown lock", "Future"])
            XCTAssertEqual(notes.filter { $0.origin == .appleNotes }.map(\.title), ["Workshop"])
            direct = notes.first { $0.title == "Workshop" }
            // Same database through the unmarked path used for backups and prior uploads.
            legacy = MacContextScraper.collectNotes(dbPath: db.path).first { $0.title == "Workshop" }
            try writeSQLite(home.appendingPathComponent("Library/Group Containers/9K33E3U3T4.net.shinyfrog.bear/Application Data/database.sqlite"), sql: """
                CREATE TABLE ZSFNOTE (ZTITLE TEXT, ZTEXT TEXT, ZMODIFICATIONDATE REAL, ZTRASHED INTEGER, ZARCHIVED INTEGER, ZENCRYPTED INTEGER);
                INSERT INTO ZSFNOTE VALUES ('Workshop', '\(text)', \(modified), 0, 0, 0);
                """)
            let other = try XCTUnwrap(MacContextScraper.collectKnowledgeNotes(homeDirectory: home, now: date).first)
            XCTAssertEqual(other.title, direct?.title)
            XCTAssertEqual(other.excerpt, text)
            XCTAssertNil(other.origin)
        }
        let saved = try XCTUnwrap(legacy), marked = try XCTUnwrap(direct)
        XCTAssertNil(saved.origin)
        let oldBytes = Data(#"{"excerpt":"Proof sheets are stored in the violet drawer.","folder":"Studio","modifiedIso":"2026-01-05T12:00:00Z","title":"Workshop"}"#.utf8)
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.sortedKeys]
        XCTAssertEqual(try JSONDecoder().decode(DeviceNotePayload.self, from: oldBytes), saved)
        XCTAssertEqual(try encoder.encode(saved), oldBytes)
        let enabled = ["notes", "reminders"]
        for (row, expected) in [(saved, "768f1d28b5c99682a7ee588dc0e8a51817efa04c4d148f94f871899a52c4f14f"),
                                (marked, "3d3f7cb65f8dd77f9d8ed1866cbaddfe3fb69a2ac82c72393fb9b64ed0569e87")] {
            var sections = DeviceContextSectionsPayload()
            sections.notes = [row]
            sections.reminders = [DeviceReminderPayload(title: "Trim sheets", list: "Studio")]
            let hash = MacContextScraper.computeContentHash(sections: sections, enabledSources: enabled)
            XCTAssertEqual(hash, expected)
            XCTAssertEqual(MacContextScraper.scanComparison(sections).notes, [saved])
            let payload = SyncDeviceContextPayload(deviceId: "notebook", deviceName: "Notebook", platform: "macos",
                osVersion: "", contentHash: hash, enabledSources: enabled, clearDisabled: true, sections: sections)
            var packets: [JSON] = []
            _ = try await payload.upload(limit: encoder.encode(payload).count - 1) { args in
                packets.append(.object(args))
                return try JSON.object([:]).decode()
            }
            XCTAssertEqual(packets.count, 2)
            let start = try XCTUnwrap(packets.first), end = try XCTUnwrap(packets.last)
            XCTAssertEqual(start["contentHash"], "uploading")
            XCTAssertEqual(start["transfer"]?["id"], end["transfer"]?["id"])
            XCTAssertEqual(start["transfer"]?["index"], 0)
            XCTAssertEqual(end["transfer"]?["index"], 1)
            XCTAssertEqual(end["transfer"]?["count"], 2)
            XCTAssertEqual(start["sections"]?["reminders"]?[0]?["title"], "Trim sheets")
            XCTAssertNil(start["sections"]?["notes"])
            XCTAssertEqual(end["sections"]?["notes"]?[0]?["origin"]?.string, row.origin?.rawValue)
            XCTAssertEqual(end["sections"]?["notes"]?[0]?["excerpt"]?.string, text)
            XCTAssertEqual(end["contentHash"]?.string, expected)
            XCTAssertNil(end["baseHash"])
        }
        var capped = DeviceContextSectionsPayload()
        capped.notes = [marked, marked, marked]
        let limit = try encoder.encode([saved, saved, marked]).count
        MacContextScraper.enforceSectionByteBudgets(&capped, maxBytesPerSection: limit)
        XCTAssertEqual(capped.notes, [marked, saved, saved])
        XCTAssertEqual(MacContextScraper.scanComparison(capped).notes, [saved, saved, saved])
    }

    func testNotesMailBrowsingKnowledgeCAndFilesCollectors() throws {
        try withTempDir { home in
            let notesURL = home.appendingPathComponent("NoteStore.sqlite")
            try writeSQLite(notesURL, sql: "CREATE TABLE ZICCLOUDSYNCINGOBJECT (Z_PK INTEGER PRIMARY KEY, ZTITLE1 TEXT, ZTITLE2 TEXT, ZFOLDER INTEGER, ZNOTEDATA INTEGER, ZMODIFICATIONDATE1 REAL, ZSNIPPET TEXT, ZMARKEDFORDELETION INTEGER, ZISPASSWORDPROTECTED INTEGER); CREATE TABLE ZICNOTEDATA (Z_PK INTEGER PRIMARY KEY, ZDATA BLOB); INSERT INTO ZICCLOUDSYNCINGOBJECT VALUES (10, NULL, 'Work', NULL, NULL, 0, NULL, 0, 0), (1, 'Product Roadmap', NULL, 10, NULL, 780000000, 'Ship Mac context integration before beta', 0, 0), (2, 'Bank Vault PINs', NULL, 10, NULL, 780000100, 'Secret pin 4433', 0, 1), (3, 'Deleted Draft', NULL, 10, NULL, 780000200, 'Old stuff', 1, 0);")
            let notes = MacContextScraper.collectNotes(dbPath: notesURL.path)
            XCTAssertEqual(notes.count, 1); XCTAssertEqual(notes[0].title, "Product Roadmap"); XCTAssertEqual(notes[0].folder, "Work")

            let nowUnix = Int64(Date().timeIntervalSince1970) - 3600, mailRoot = home.appendingPathComponent("Mail", isDirectory: true)
            let extraHumans = (6...16).map { "INSERT INTO addresses VALUES (\($0), 'F\($0)', 'f\($0)@ex.org'); INSERT INTO subjects VALUES (\($0), 'Update \($0)'); INSERT INTO summaries VALUES (\($0), 'Note \($0)'); INSERT INTO messages VALUES (\($0), \($0), \($0), 1, \(nowUnix - Int64($0 * 60)), \(nowUnix - Int64($0 * 60)), 0, 1, 0, 0, \($0));" }.joined()
            try writeSQLite(mailRoot.appendingPathComponent("V11/MailData/Envelope Index"), sql: "CREATE TABLE addresses (ROWID INTEGER PRIMARY KEY, comment TEXT, address TEXT); CREATE TABLE subjects (ROWID INTEGER PRIMARY KEY, subject TEXT); CREATE TABLE mailboxes (ROWID INTEGER PRIMARY KEY, url TEXT); CREATE TABLE summaries (ROWID INTEGER PRIMARY KEY, summary TEXT); CREATE TABLE recipients (ROWID INTEGER PRIMARY KEY, message INTEGER, address INTEGER); CREATE TABLE messages (ROWID INTEGER PRIMARY KEY, sender INTEGER, subject INTEGER, mailbox INTEGER, date_received INTEGER, date_sent INTEGER, deleted INTEGER, read INTEGER, flagged INTEGER, flags INTEGER, summary INTEGER); INSERT INTO addresses VALUES (1, 'Anna', 'anna@partner.co'), (2, 'Substack', 'digest@substack.com'), (3, 'Store', 'deals@shop.example'), (4, 'Xaver', 'xaver@tilo.so'), (5, 'Figma Billing', 'no-reply@figma.com'); INSERT INTO subjects VALUES (1, 'Action required: Your Figma invoice is past due'), (2, 'Black Friday 50% off flash sale!'), (3, 'Weekly digest: top tech posts'), (4, 'Re: Munich dinner Dec 10'), (5, 'Receipt for your payment to Figma'), (17, 'Your login verification code is 883211'), (18, 'Q4 Board Update'), (20, 'Re: Vendor onboarding KYC'); INSERT INTO mailboxes VALUES (1, 'imap://a/INBOX'), (2, 'imap://a/Sent%20Messages'), (3, 'imap://a/Junk'), (4, 'imap://a/Drafts'), (5, 'imap://a/Archive'); INSERT INTO summaries VALUES (1, 'Invoice #42 past due'), (2, 'Sale'), (3, 'News'), (4, 'Booked table'), (5, 'Thank you for your payment'), (18, 'Drafting Q4...'), (20, 'Sent KYC docs'); INSERT INTO messages VALUES (1, 5, 1, 1, \(nowUnix - 600), 0, 0, 0, 1, 0, 1), (2, 3, 2, 1, \(nowUnix), 0, 0, 1, 0, 0, 2), (3, 2, 3, 1, \(nowUnix - 100), 0, 0, 1, 0, 0, 3), (4, 4, 4, 2, 0, \(nowUnix - 200), 0, 1, 0, 0, 4), (5, 5, 5, 1, \(nowUnix - 300), 0, 0, 1, 0, 0, 5), (17, 3, 17, 1, \(nowUnix - 50), 0, 0, 1, 0, 0, NULL), (18, 1, 18, 4, \(nowUnix - 400), \(nowUnix - 400), 0, 1, 0, 0, 18), (19, 1, 1, 3, \(nowUnix - 10), 0, 0, 1, 0, 0, 1), (20, 4, 20, 5, \(nowUnix - 150), \(nowUnix - 150), 0, 1, 0, 0, 20); INSERT INTO recipients VALUES (1, 4, 1), (2, 20, 1); \(extraHumans)")
            let rawRFC822 = "From: Anna <anna@partner.co>\nSubject: Vendor onboarding\nContent-Type: text/plain; charset=utf-8\n\nHi team, here is the full onboarding KYC confirmation body for review.\n"
            let emlxBody = "\(rawRFC822.utf8.count)\n\(rawRFC822)"
            try writeText(emlxBody, to: mailRoot.appendingPathComponent("V11/AccountA/Archive.mbox/Data/0/Messages/20.emlx"))
            let mail = MacContextScraper.collectMail(mailRootPath: mailRoot.path, ownEmails: ["xaver@tilo.so"])
            XCTAssertTrue(mail.contains { $0.subject.contains("past due") && $0.mailbox.contains("unread") && $0.mailbox.contains("flagged") && $0.direction == "inbound" })
            XCTAssertTrue(mail.contains { $0.subject.contains("Receipt for your payment to Figma") })
            XCTAssertTrue(mail.contains { $0.mailbox == "Draft" && $0.direction == "draft" && $0.subject.contains("Q4 Board Update") })
            XCTAssertTrue(mail.contains { $0.subject.contains("Munich dinner") && $0.sender.hasPrefix("To:") && $0.direction == "outbound" })
            XCTAssertTrue(mail.contains { $0.subject.contains("Vendor onboarding KYC") && $0.direction == "outbound" && $0.body.contains("full onboarding KYC confirmation body") })
            XCTAssertFalse(mail.contains { $0.subject.contains("Black Friday") || $0.subject.contains("Weekly digest") || $0.subject.contains("883211") })

            try writeText(#"{"roots":{"bookmark_bar":{"name":"Bar","type":"folder","children":[{"type":"url","name":"Rust Docs","url":"https://doc.rust-lang.org/std/?token=abc"}]}}}"#, to: home.appendingPathComponent("Library/Application Support/Google/Chrome/Default/Bookmarks"))
            XCTAssertEqual(MacContextScraper.collectBrowsing(homeDirectory: home).bookmarks.first?.domain, "doc.rust-lang.org")

            let knowURL = home.appendingPathComponent("knowledgeC.db"), startApple = Date().timeIntervalSince1970 - 978_307_200 - 3600
            try writeSQLite(knowURL, sql: "CREATE TABLE ZOBJECT (ZSTREAMNAME TEXT, ZVALUESTRING TEXT, ZSTARTDATE REAL, ZENDDATE REAL); INSERT INTO ZOBJECT VALUES ('/app/usage', 'com.apple.dt.Xcode', \(startApple), \(startApple + 1800));")
            let apps = MacContextScraper.collectApps(applicationDirectories: [], knowledgeDBPath: knowURL.path)
            XCTAssertEqual(apps.apps.first?.bundleId, "com.apple.dt.Xcode"); XCTAssertEqual(apps.apps.first?.minutes30d, 30); XCTAssertEqual(apps.activeHoursHistogram.count, 24)

            try writeText("[remote \"origin\"]\n\turl = https://user:secret_tok@github.com/tilo-os/tilo.git\n", to: home.appendingPathComponent("dev/tilo/.git/config"))
            try writeText("[user]\n\tname = Ada Lovelace\n\temail = ada@tilo.sh\n", to: home.appendingPathComponent(".gitconfig"))
            try writeData(Data([0x89, 0x50, 0x4E, 0x47]), to: home.appendingPathComponent("Downloads/Bildschirmfoto 2026-11-28.png"))
            try writeText("secret_key=12345", to: home.appendingPathComponent("Downloads/my_secrets.txt"))
            try writeText("Q4 Tax Filing Checklist: submit VAT return by Dec 15.", to: home.appendingPathComponent("Downloads/tax-checklist.md"))
            try writeText("Q4 VAT summary due Dec 10", to: home.appendingPathComponent("Documents/Taxes/vat-2026.txt"))

            let profile = MacContextScraper.collectProfile(homeDirectory: home)
            XCTAssertEqual(profile.gitName, "Ada Lovelace"); XCTAssertEqual(profile.gitEmail, "ada@tilo.sh")
            let files = MacContextScraper.collectFiles(homeDirectory: home), repo = files.first { $0.kind == "git-repo" }
            XCTAssertEqual(repo?.name, "tilo"); XCTAssertEqual(repo?.detail, "github.com/tilo-os/tilo"); XCTAssertFalse(repo?.detail.contains("secret_tok") == true)
            XCTAssertFalse(files.contains { $0.name.contains("Bildschirmfoto") || $0.name.contains("secrets") })
            XCTAssertTrue(files.contains { $0.name == "tax-checklist.md" && $0.readmeExcerpt.contains("Q4 Tax Filing Checklist") })
            XCTAssertTrue(files.contains { $0.name == "vat-2026.txt" && $0.folder == "Documents/Taxes" })
        }
    }

    func testPermissionsBudgetsErrorsAndVaultExportParsing() throws {
        let grants: Set<MacContextPermissionKind> = [.calendar, .reminders]
        XCTAssertEqual(MacContextPermissionsManager.resolvePermissionState(osState: .notDetermined, kind: .calendar, confirmedGrants: grants), .granted)
        XCTAssertEqual(MacContextPermissionsManager.resolvePermissionState(osState: .notDetermined, kind: .contacts, confirmedGrants: grants), .notDetermined)
        XCTAssertEqual(MacContextPermissionsManager.resolvePermissionState(osState: .denied, kind: .calendar, confirmedGrants: grants), .denied)

        var sections = DeviceContextSectionsPayload()
        sections.messages = (0..<40).map { i in
            DeviceMessageThreadPayload(contactName: "Person \(i) Ümlaut 🚀", handle: "+49170000\(String(format: "%04d", i))", service: "iMessage", isGroup: false, messageCount30d: 100 - i, lastMessageIso: "2026-11-28T12:00:00Z", recentSnippets: [String(repeating: "Überblick-Nachricht-\(i) ", count: 12), String(repeating: "Projektplanung-\(i) ", count: 12)])
        }
        let budget = 4 * 1024
        XCTAssertGreaterThan(try JSONEncoder().encode(sections.messages).count, budget)
        MacContextScraper.enforceSectionByteBudgets(&sections, maxBytesPerSection: budget)
        let kept = try XCTUnwrap(sections.messages)
        XCTAssertEqual(kept.first?.contactName, "Person 0 Ümlaut 🚀"); XCTAssertLessThanOrEqual(try JSONEncoder().encode(kept).count, budget)
        XCTAssertEqual((TiloEngine.Problem.refused(code: "refused", reason: "limit") as Error).localizedDescription, "limit")
        XCTAssertEqual((TiloEngine.Problem.notOpen as Error).localizedDescription, "Tilo is not connected yet.")

        let plainJSON = #"{"items":[{"type":1,"name":"Linear","login":{"username":"ada@example.org","password":"p1","totp":"otpauth://totp/Linear?secret=JBSWY3DPEHPK3PXP","uris":[{"uri":"https://trello.com/login"}]}},{"type":1,"name":"Chase Bank","login":{"username":"x","password":"p2","uris":[{"uri":"https://secure.chase.com/web/auth"}]}}]}"#
        let pass = "correct-horse-battery-staple", salt = "ada@example.org", iters = 10_000
        let prk = SymmetricKey(data: try testPBKDF2(Data(pass.utf8), salt: Data(salt.utf8), rounds: UInt32(iters), sha256: true))
        let encKey = HKDF<SHA256>.expand(pseudoRandomKey: prk, info: Data("enc".utf8), outputByteCount: 32).withUnsafeBytes { Data($0) }
        let macKey = HKDF<SHA256>.expand(pseudoRandomKey: prk, info: Data("mac".utf8), outputByteCount: 32)
        let iv = Data(repeating: 0x17, count: 16), ct = try testAESCBCEncrypt(Data(plainJSON.utf8), key: encKey, iv: iv)
        let mac = Data(HMAC<SHA256>.authenticationCode(for: iv + ct, using: macKey))
        let bwData = try JSONSerialization.data(withJSONObject: ["encrypted": true, "passwordProtected": true, "salt": salt, "kdfIterations": iters, "kdfType": 0, "data": "2.\(iv.base64EncodedString())|\(ct.base64EncodedString())|\(mac.base64EncodedString())"])
        XCTAssertThrowsError(try MacMigration.decryptBitwardenEncryptedJSON(bwData, masterPassword: "wrong"))
        let bw = try MacMigration.decryptBitwardenEncryptedJSON(bwData, masterPassword: pass)
        XCTAssertEqual(bw.count, 2)
        XCTAssertEqual(bw.first { $0.candidate.title == "Linear" }?.totpSeed, "JBSWY3DPEHPK3PXP")
        XCTAssertEqual(bw.first { $0.candidate.title == "Chase Bank" }?.candidate.selected, false)

        try withTempDir { dir in
            let cxfURL = dir.appendingPathComponent("apple-passwords.json")
            try writeText(#"{"accounts":[{"items":[{"title":"GitHub","scope":{"urls":["https://github.com/login"]},"credentials":[{"type":"basic-auth","userName":{"value":"xaver"},"password":{"value":"gh-pass-123"}},{"type":"totp","secret":"MFRGGZDFMZTWQ2LK"}]}]}]}"#, to: cxfURL)
            guard case .ready(_, let cxf) = try MacMigration.parsePasswordExportFile(cxfURL) else { return XCTFail("Expected ready CXF") }
            XCTAssertEqual(cxf.first?.candidate.origin, "https://github.com"); XCTAssertEqual(cxf.first?.totpSeed, "MFRGGZDFMZTWQ2LK")
        }
        let csv = MacMigration.parseGenericPasswordCSV("Title,URL,Username,Password,Notes,OTPAuth\nForgejo,https://code.tilo.so/user/login,xaver,p1,,\nSparkasse,https://banking.sparkasse.de,12345,p2,,\n")
        XCTAssertEqual(csv.count, 2); XCTAssertTrue(csv[0].candidate.selected); XCTAssertTrue(csv[1].candidate.isHighRisk && !csv[1].candidate.selected)
    }

    @MainActor
    func testOnboardingStepIsScopedPerWorkspaceAndIgnoresLegacyGlobalFlag() async throws {
        let suite = "tilo.test.mac-context.\(UUID().uuidString)", defaults = try XCTUnwrap(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }
        defaults.set(true, forKey: "TiloMacContextOnboarded"); defaults.set("stale-hash", forKey: "TiloMacContextLastHash")
        let engine = TiloEngine(settings: try ShellSettings(site: "https://tilo.example.com"), store: .keepsNothing)
        engine.loads = { _ in }
        let coord = MacContextCoordinator(engine: engine, defaults: defaults) { _ in
            XCTFail("An unchecked session must never activate local Mac services")
        }
        XCTAssertFalse(coord.currentState.hasCompletedOnboardingStep)
        coord.handleSignedIn(personID: "person-1", workspaceID: "ws-old", verifyPrimary: { false })
        XCTAssertFalse(coord.currentState.hasCompletedOnboardingStep)
        await coord.completeOnboardingStep()
        XCTAssertFalse(coord.currentState.hasCompletedOnboardingStep, "An unchecked session cannot release the hold")
        defaults.set(["person-1:ws-old"], forKey: "TiloMacContextOnboardedWorkspaces")
        coord.handleSignedOut(); XCTAssertFalse(coord.currentState.hasCompletedOnboardingStep)
        coord.handleSignedIn(personID: "person-1", workspaceID: "ws-old", verifyPrimary: { false })
        XCTAssertFalse(coord.currentState.hasCompletedOnboardingStep, "An old device preference cannot confirm a briefing")
        coord.handleSignedOut()
        coord.handleSignedIn(personID: "person-1", workspaceID: "ws-fresh-after-wipe", verifyPrimary: { false })
        XCTAssertFalse(coord.currentState.hasCompletedOnboardingStep)
    }

    func testBroadenedMigrationMCPDevAuthMailAndProjectDiscovery() throws {
        try withTempDir { home in
            try writeText("Host work-forge\n  HostName git.company.example\n  Port 2222\n  IdentityFile ~/.ssh/company_custom_key\n", to: home.appendingPathComponent(".ssh/config"))
            var kb = Data("openssh-key-v1\0".utf8)
            func sshStr(_ s: String) { let d = Data(s.utf8); kb.append(be32(UInt32(d.count)) + d) }
            sshStr("none"); sshStr("none"); sshStr(""); kb.append(be32(1))
            let alg = Data("ssh-ed25519".utf8), pub = be32(UInt32(alg.count)) + alg + be32(32) + Data(repeating: 0x11, count: 32)
            kb.append(be32(UInt32(pub.count)) + pub)
            try writeText("-----BEGIN OPENSSH PRIVATE KEY-----\n\(kb.base64EncodedString())\n-----END OPENSSH PRIVATE KEY-----\n", to: home.appendingPathComponent(".ssh/company_custom_key"))

            for (rel, body) in [
                (".config/t/config.toml", "server = \"https://t.tilo.so\"\ntoken = \"tok_test_1234567890abcdef\"\n"),
                (".config/fgj/config.yaml", "hosts:\n  code.tilo.so:\n    hostname: code.tilo.so\n    token: 0123456789abcdef0123456789abcdef01234567\n    user: xemmerling\n"),
                (".config/gh/hosts.yml", "github.com:\n  user: octocat\n  oauth_token: gho_testtoken1234567890\n"),
                (".config/glab-cli/config.yml", "hosts:\n  gitlab.acme.example:\n    token: glpat-testtoken1234567890\n    user: alice\n"),
                (".config/tea/config.yml", "logins:\n  - name: codeberg\n    url: https://codeberg.org\n    token: tea_testtoken1234567890\n    user: alice\n"),
                (".netrc", "machine api.internal.example login bob password netrc_secret_token_9999\n"),
                (".npmrc", "//registry.npmjs.org/:_authToken=npm_test_token_12345678\n//npm.pkg.github.com/:_authToken=${GITHUB_TOKEN}\n"),
                (".cargo/config.toml", "[registries.corp]\nindex = \"sparse+https://crates.corp.example/index/\"\n"),
                (".cargo/credentials.toml", "[registry]\ntoken = \"cio_test_token_12345678\"\n[registries.corp]\ntoken = \"corp_cargo_token_123456\"\n"),
                (".pypirc", "[pypi]\nusername = __token__\npassword = pypi-test-token-12345678\n"),
                ("Library/Application Support/com.vercel.cli/auth.json", #"{"token":"vercel_test_token_123456"}"#),
                (".fly/config.yml", "access_token: FlyV1_test_token_123456\n"),
                (".sentryclirc", "[auth]\ntoken=sntrys_test_token_123456\n[defaults]\nurl=https://sentry.acme.example/\n"),
                (".cache/huggingface/token", "hf_test_token_1234567890"),
                (".claude.json", #"{"mcpServers":{"yc-mcp":{"type":"http","url":"https://mcp.ycombinator.com/mcp"}}}"#),
                (".config/opencode/opencode.json", #"{"mcp":{"internal-wiki":{"url":"https://mcp.wiki.example/mcp","headers":{"Authorization":"Bearer wiki_secret_token_123456"}},"bridged-crm":{"command":"npx","args":["-y","mcp-remote","https://mcp.crm.example/mcp","--header","Authorization: Bearer crm_token_98765432"]}}}"#),
            ] { try writeText(body, to: home.appendingPathComponent(rel)) }

            let byID = Dictionary(uniqueKeysWithValues: MacMigration.discoverDevAuth(homeDirectory: home).map { ($0.item.id, $0) })
            XCTAssertEqual(byID["ssh:company_custom_key"]?.item.places.first, "ssh://git.company.example:2222")
            for id in ["t-cli:https://t.tilo.so", "fgj-api:https://code.tilo.so", "fgj-git:https://code.tilo.so", "gh:github.com", "gh-git:https://github.com", "glab-api:https://gitlab.acme.example", "tea-git:https://codeberg.org", "netrc:https://api.internal.example", "npmrc:https://registry.npmjs.org", "cargo:https://crates.io", "cargo:https://crates.corp.example", "pypi:https://upload.pypi.org", "cli:vercel", "cli:fly", "cli:sentry:https://sentry.acme.example", "cli:huggingface"] {
                XCTAssertNotNil(byID[id], "Missing \(id)")
            }
            XCTAssertNil(byID["npmrc:https://npm.pkg.github.com"])

            let projDir = home.appendingPathComponent("dev/my-app", isDirectory: true)
            try writeText(#"{"mcpServers":{"team-ops":{"url":"https://mcp.teamops.example/mcp"}}}"#, to: projDir.appendingPathComponent(".mcp.json"))
            let found = MacMigration.discoverMCPServersWithAuth(homeDirectory: home, installedAppNamesAndBundles: ["Slack", "Figma", "com.linear"], browsingDomains: ["notion.so", "vercel.com", "app.hubspot.com"], gitRemoteHosts: ["github.com", "gitlab.com"], projectDirectories: [projDir])
            let addrs = Set(found.items.map(\.address))
            for u in ["https://mcp.ycombinator.com/mcp", "https://mcp.wiki.example/mcp", "https://mcp.crm.example/mcp", "https://mcp.teamops.example/mcp", "https://mcp.linear.app/mcp", "https://mcp.figma.com/mcp", "https://mcp.slack.com/mcp", "https://api.githubcopilot.com/mcp/", "https://gitlab.com/api/v4/mcp"] {
                XCTAssertTrue(addrs.contains(u), "Missing \(u)")
            }
            XCTAssertEqual(found.items.first { $0.address == "https://mcp.slack.com/mcp" }?.requiresCredentials, true)
            XCTAssertEqual(found.bearerTokensByAddress["https://mcp.wiki.example/mcp"], "wiki_secret_token_123456")
            XCTAssertEqual(found.bearerTokensByAddress["https://mcp.crm.example/mcp"], "crm_token_98765432")

            let emails = MacMigration.discoverLocalEmailAccounts(homeDirectory: home, meEmails: ["ada@gmail.com", "ada@example.org"], gitEmail: "ada@example.org", displayName: "Ada")
            XCTAssertEqual(emails.map(\.address), ["ada@example.org", "ada@gmail.com"]); XCTAssertTrue(MacMigration.isStandardOAuthDomain("ada@gmail.com"))

            try writeText("ref: refs/heads/main\n", to: projDir.appendingPathComponent(".git/HEAD"))
            try writeText("[package]\nname = \"my-app\"\n", to: projDir.appendingPathComponent("Cargo.toml"))
            try writeText("# My App\nBuilds awesome tools.\n", to: projDir.appendingPathComponent("README.md"))
            try writeText("# Q4 Roadmap\nLaunch v2 billing and multi-region sync.\n", to: projDir.appendingPathComponent("ROADMAP.md"))
            try writeText("SECRET_KEY=supersecret\n", to: projDir.appendingPathComponent(".env"))
            try writeText("-----BEGIN OPENSSH PRIVATE KEY-----\n", to: projDir.appendingPathComponent("deploy.pem"))
            let vaultDir = home.appendingPathComponent("KnowledgeVault", isDirectory: true)
            try FileManager.default.createDirectory(at: vaultDir.appendingPathComponent(".obsidian"), withIntermediateDirectories: true)
            try writeText("# Daily\n", to: vaultDir.appendingPathComponent("Index.md"))
            try writeText("{\"vaults\":{\"v1\":{\"path\":\"\(vaultDir.path)\"}}}", to: home.appendingPathComponent("Library/Application Support/obsidian/obsidian.json"))

            let projects = MacProjectScanner.scanProjects(homeDirectory: home, runGitCLI: false), app = try XCTUnwrap(projects.first { $0.name == "my-app" })
            XCTAssertEqual(app.branch, "main"); XCTAssertEqual(app.stack, ["Rust"])
            XCTAssertTrue(app.readmeExcerpt.contains("Builds awesome tools"))
            XCTAssertTrue(app.readmeExcerpt.contains("Launch v2 billing"))
            XCTAssertTrue(projects.contains { $0.name == "KnowledgeVault" && $0.stack.contains("Obsidian") })
            let clean = MacProjectScanner.enumerateCleanFiles(in: projDir).map(\.relativePath)
            XCTAssertTrue(clean.contains("Cargo.toml")); XCTAssertFalse(clean.contains(".env") || clean.contains("deploy.pem"))
            XCTAssertEqual(MacProjectScanner.workspaceFolderName(for: "team/my-app"), "team-my-app")
        }
    }

    func testWalletWorkflowsDictationAIAgentsExtendedTabsAndDeltaSync() throws {
        try withTempDir { tmp in
            let now = Date(), appleNow = now.timeIntervalSince1970 - 978_307_200, dayISO = String(now.ISO8601Format().prefix(10))
            let passesURL = tmp.appendingPathComponent("passes23.sqlite"), financeURL = tmp.appendingPathComponent("finance_local.db")
            try writeSQLite(passesURL, sql: "CREATE TABLE payment_transaction (pid INTEGER PRIMARY KEY, merchant_name TEXT, merchant_raw_name TEXT, amount INTEGER, currency_code TEXT, merchant_industry_category TEXT, locality TEXT, recurring INTEGER, transaction_date REAL, start_station TEXT, end_station TEXT, dpan_identifier TEXT); CREATE TABLE pass (pid INTEGER PRIMARY KEY, organization_name TEXT, relevant_date REAL, expiration_date REAL, voided INTEGER, revoked INTEGER, card_type INTEGER, transit_pass_type INTEGER, sanitized_pan TEXT, primary_account_suffix TEXT, authentication_token TEXT); INSERT INTO payment_transaction VALUES (1, 'REWE', 'REWE MARKT', 452000, 'EUR', 'Grocery', 'Munich', 0, \(appleNow - 86400), '', '', 'SECRET-DPAN-9999'), (2, 'REWE', 'REWE MARKT', 248000, 'EUR', 'Grocery', 'Munich', 0, \(appleNow - 172800), '', '', 'SECRET-DPAN-9999'), (3, 'Cloud Gym', 'CLOUD GYM', 490000, 'EUR', 'Fitness', 'Munich', 1, \(appleNow - 259200), '', '', 'SECRET-DPAN-9999'), (4, 'MVV Munich', 'MVV', 39000, 'EUR', 'Transit', 'Munich', 0, \(appleNow - 300000), 'Marienplatz', 'Airport', 'SECRET-DPAN-9999'); INSERT INTO pass VALUES (1, 'Lufthansa', \(appleNow + 5 * 86400), 0, 0, 0, 0, 0, '4242-SECRET-PAN', '4242', 'tok_secret_auth_999'), (2, 'Sparkasse', 0, 0, 0, 0, 1, 0, '5555-SECRET-PAN', '5555', 'tok_secret_bank_888');")
            try writeSQLite(financeURL, sql: "CREATE TABLE ZECOMMERCEORDERCONTENT (Z_PK INTEGER PRIMARY KEY, ZCREATEDDATE REAL); CREATE TABLE ZORDERMERCHANT (Z_PK INTEGER PRIMARY KEY, ZECOMMERCEORDERCONTENT INTEGER, ZHIGHLEVELDOMAIN TEXT); CREATE TABLE ZORDERPAYMENT (Z_PK INTEGER PRIMARY KEY, ZECOMMERCEORDERCONTENT INTEGER, ZTOTALAMOUNT REAL, ZTOTALCURRENCYCODE TEXT); CREATE TABLE ZORDERSHIPPINGFULFILLMENT (Z_PK INTEGER PRIMARY KEY, ZECOMMERCEORDERCONTENT INTEGER, ZCARRIER TEXT, ZESTIMATEDDELIVERYDATE REAL, ZDELIVERYDATE REAL); CREATE TABLE ZORDERRETURNINFO (Z_PK INTEGER PRIMARY KEY, ZECOMMERCEORDERCONTENT INTEGER, ZRETURNDEADLINE REAL); INSERT INTO ZECOMMERCEORDERCONTENT VALUES (1, \(appleNow - 86400)); INSERT INTO ZORDERMERCHANT VALUES (1, 1, 'apple.com'); INSERT INTO ZORDERPAYMENT VALUES (1, 1, 135.90, 'EUR'); INSERT INTO ZORDERSHIPPINGFULFILLMENT VALUES (1, 1, 'DHL', \(appleNow + 2 * 86400), 0); INSERT INTO ZORDERRETURNINFO VALUES (1, 1, \(appleNow + 14 * 86400));")
            let wallet = MacWalletCollector.collectWalletSignals(passesDBPath: passesURL.path, financeLocalDBPath: financeURL.path, sourceTag: "Mac", now: now).joined(separator: "\n")
            for m in ["EUR 122.90 (4 tx)", "Cloud Gym (1x, EUR 49.00, recurring", "REWE (2x, EUR 70.00", "Marienplatz -> Airport", "Wallet pass (Mac): Lufthansa", "Sparkasse [card]", "apple.com, EUR 135.90, via DHL", "return deadline", "Recent Apple Pay payment"] { XCTAssertTrue(wallet.contains(m), "Missing \(m)") }
            for s in ["4242", "5555", "SECRET-DPAN", "tok_secret"] { XCTAssertFalse(wallet.contains(s)) }

            try writeSQLite(tmp.appendingPathComponent("Library/Group Containers/JLMPQHK86H.com.culturedcode.ThingsMac/ThingsData-1/Things Database.thingsdatabase/main.sqlite"), sql: "CREATE TABLE TMArea (uuid TEXT, title TEXT); CREATE TABLE TMTask (uuid TEXT, title TEXT, type INTEGER, status INTEGER, trashed INTEGER, deadline INTEGER, stopDate REAL, project TEXT, area TEXT, notes TEXT, userModificationDate REAL); INSERT INTO TMArea VALUES ('a1', 'Finance'); INSERT INTO TMTask VALUES ('t1', 'File quarterly VAT return', 0, 0, 0, \((2026 << 16) | (12 << 12) | (10 << 7)), 0, '', 'a1', 'Send to tax advisor', \(now.timeIntervalSince1970));")
            let things = MacContextScraper.collectThingsTasks(homeDirectory: tmp, now: now)
            XCTAssertEqual(things.first?.list, "Things: Finance"); XCTAssertEqual(things.first?.dueIso, "2026-12-10")

            let vault = tmp.appendingPathComponent("DailyVault", isDirectory: true)
            try writeText("# Today\n- [ ] Send revised contract to Bob\n- [x] Pay Figma invoice\n", to: vault.appendingPathComponent("today.md"))
            try writeText("{\"vaults\":{\"v1\":{\"path\":\"\(vault.path)\"}}}", to: tmp.appendingPathComponent("Library/Application Support/obsidian/obsidian.json"))
            try writeSQLite(tmp.appendingPathComponent("Library/Group Containers/9K33E3U3T4.net.shinyfrog.bear/Application Data/database.sqlite"), sql: "CREATE TABLE ZSFNOTE (ZTITLE TEXT, ZTEXT TEXT, ZMODIFICATIONDATE REAL, ZTRASHED INTEGER, ZARCHIVED INTEGER, ZENCRYPTED INTEGER); INSERT INTO ZSFNOTE VALUES ('Q4 Goals', 'Ship open-loops reconciliation', \(appleNow), 0, 0, 0), ('Private Vault', 'super secret', \(appleNow), 0, 0, 1);")
            try writeText(#"{"cache":"{\"state\":{\"documents\":{\"d1\":{\"title\":\"Weekly Design Sync\",\"updated_at\":\"2026-11-29T10:00:00Z\",\"notes_markdown\":\"Action item: share updated deck\"}}}}"}"#, to: tmp.appendingPathComponent("Library/Application Support/Granola/cache-v3.json"))
            let kNotes = MacContextScraper.collectKnowledgeNotes(homeDirectory: tmp, now: now)
            XCTAssertTrue(kNotes.contains { $0.folder == "Obsidian/DailyVault" && $0.excerpt.contains("Send revised contract") })
            XCTAssertTrue(kNotes.contains { $0.folder == "Bear" && $0.title == "Q4 Goals" } && !kNotes.contains { $0.title == "Private Vault" })
            XCTAssertTrue(kNotes.contains { $0.folder == "Granola Meetings" && $0.title == "Weekly Design Sync" })

            try writeSQLite(tmp.appendingPathComponent("Library/Safari/CloudTabs.db"), sql: "CREATE TABLE cloud_tabs (title TEXT, url TEXT); INSERT INTO cloud_tabs VALUES ('Figma Billing', 'https://www.figma.com/billing?token=x');")
            try writeText(#"{"sidebar":{"containers":[{"items":[{"title":"Flight","data":{"tab":{"savedURL":"https://www.lufthansa.com/booking?pnr=XYZ"}}}]}]}}"#, to: tmp.appendingPathComponent("Library/Application Support/Arc/StorableSidebar.json"))
            let urlB = Data("https://trello.com/c/ENG-42?token=secret".utf8)
            var body = le32(7) + le32(0) + le32(UInt32(urlB.count)) + urlB; while body.count % 4 != 0 { body.append(0) }
            let t16 = Array("ENG-42 Mobile Sync".utf16); body.append(le32(UInt32(t16.count)))
            for u in t16 { body.append(contentsOf: [UInt8(u & 0xFF), UInt8(u >> 8)]) }; while body.count % 4 != 0 { body.append(0) }
            let cmd = le32(UInt32(body.count)) + body, sz16 = UInt16(1 + cmd.count)
            try writeData(Data("SNSS".utf8) + Data([1, 0, 0, 0, UInt8(sz16 & 0xFF), UInt8(sz16 >> 8), 6]) + cmd, to: tmp.appendingPathComponent("Library/Application Support/Google/Chrome/Default/Sessions/Session_1337"))
            let ffJSON = Data(#"{"windows":[{"tabs":[{"index":1,"entries":[{"url":"https://docs.stripe.com/billing?key=abc","title":"Stripe Billing Docs"}]}]}]}"#.utf8)
            let dst = UnsafeMutablePointer<UInt8>.allocate(capacity: ffJSON.count + 256); defer { dst.deallocate() }
            let compLen = ffJSON.withUnsafeBytes { compression_encode_buffer(dst, ffJSON.count + 256, $0.bindMemory(to: UInt8.self).baseAddress!, ffJSON.count, nil, COMPRESSION_LZ4_RAW) }
            try writeData(Data("mozLz40\0".utf8) + le32(UInt32(ffJSON.count)) + Data(bytes: dst, count: compLen), to: tmp.appendingPathComponent("Library/Application Support/Firefox/Profiles/abc.default/sessionstore-backups/recovery.jsonlz4"))
            let tabs = MacContextScraper.collectOpenBrowserTabs(homeDirectory: tmp)
            XCTAssertTrue(tabs.contains { $0.domain == "figma.com" && $0.browser == "Safari" } && tabs.contains { $0.domain == "lufthansa.com" && $0.browser == "Arc" })
            XCTAssertTrue(tabs.contains { $0.domain == "trello.com" && $0.browser == "Chrome" && $0.title == "ENG-42 Mobile Sync" } && tabs.contains { $0.domain == "docs.stripe.com" && $0.browser == "Firefox" })

            try writeSQLite(tmp.appendingPathComponent("Library/Application Support/Wispr Flow/flow.sqlite"), sql: "CREATE TABLE History (transcriptEntityId TEXT PRIMARY KEY, asrText TEXT, formattedText TEXT, editedText TEXT, timestamp TEXT, app TEXT, url TEXT, numWords INTEGER, isArchived INTEGER); CREATE TABLE Meetings (id TEXT PRIMARY KEY, title TEXT, createdAt TEXT, modifiedAt TEXT, isDeleted INTEGER, isTourDemo INTEGER, contentWithheld INTEGER, participantNames TEXT, deliveredSummary TEXT, summary TEXT, summaryPreview TEXT, notes TEXT); CREATE TABLE Notes (id TEXT PRIMARY KEY, title TEXT, contentPreview TEXT, content TEXT, modifiedAt TEXT, isDeleted INTEGER, pinned INTEGER); CREATE TABLE Dictionary (id TEXT PRIMARY KEY, phrase TEXT, replacement TEXT, frequencyUsed INTEGER); CREATE TABLE Todos (id TEXT PRIMARY KEY, title TEXT, status TEXT, isDeleted INTEGER, isArchived INTEGER, modifiedAt TEXT); INSERT INTO History VALUES ('h1', 'r', 'Hey team I just paid the Figma invoice and updated the deck', NULL, '\(dayISO) 18:10:00 +00:00', 'com.tinyspeck.slackmacgap', '', 12, 0), ('h2', 'r', 'my master secret passphrase 1234', NULL, '\(dayISO) 18:11:00 +00:00', 'com.1password.1password', '', 5, 0), ('h3', 'r', 'Can you review the PR by Friday morning', NULL, '\(dayISO) 18:12:00 +00:00', 'com.google.Chrome', 'https://trello.com/c/42?token=s', 8, 0), ('h4', 'r', 'Hey Tilo remind me about the board deck tomorrow', NULL, '\(dayISO) 18:13:00 +00:00', 'so.tilo.assistant', '', 9, 0); INSERT INTO Meetings VALUES ('m1', 'Product Roadmap Review', '\(dayISO)T10:00:00Z', '\(dayISO)T11:00:00Z', 0, 0, 0, 'Xaver, Anna', 'Agreed to ship open loops', NULL, NULL, NULL), ('m2', 'Welcome Tour', '\(dayISO)T10:00:00Z', '\(dayISO)T11:00:00Z', 0, 1, 0, '', 'Demo', NULL, NULL, NULL); INSERT INTO Notes VALUES ('n1', 'Investor Follow-up', 'P', 'Send updated metrics deck', '\(dayISO)T12:00:00Z', 0, 1); INSERT INTO Dictionary VALUES ('d1', 'Tilo', 'Tilo', 42), ('d2', 'Forgejo', 'Forgejo', 15); INSERT INTO Todos VALUES ('t1', 'Follow up with Sarah', 'open', 0, 0, '\(dayISO)T12:05:00Z'), ('t2', 'Pay Figma invoice', 'completed', 0, 0, '\(dayISO)T18:10:00Z');")
            try writeText(#"{"appName":"Mail","llmResult":"Thanks Bob I will send the signed contract tomorrow morning"}"#, to: tmp.appendingPathComponent("Documents/superwhisper/recordings/rec-1/meta.json"))
            let dict = MacContextScraper.collectVoiceDictation(homeDirectory: tmp, now: now)
            XCTAssertTrue(dict.messageThreads.contains { $0.service == "Wispr Flow" && $0.contactName == "Dictated in Slack" } && dict.messageThreads.contains { $0.service == "Wispr Flow" && $0.contactName == "Dictated in trello.com" } && dict.messageThreads.contains { $0.service == "Superwhisper" && $0.contactName == "Dictated in Mail" })
            XCTAssertFalse(dict.messageThreads.flatMap(\.recentSnippets).contains { $0.contains("passphrase") || $0.contains("board deck") })
            XCTAssertTrue(dict.notes.contains { $0.folder == "Wispr Flow Meetings" && $0.title == "Product Roadmap Review" } && !dict.notes.contains { $0.title == "Welcome Tour" } && dict.notes.contains { $0.title == "Personal Vocabulary (Wispr Flow)" && $0.excerpt.contains("Forgejo") })
            XCTAssertEqual(dict.reminders.count, 2)

            try writeText("Prefer concise Rust code and always run cargo test.", to: tmp.appendingPathComponent(".claude/CLAUDE.md"))
            try writeText("---\nname: release\n---\nWe ship beta builds every Tuesday morning.", to: tmp.appendingPathComponent(".claude/projects/-Users-alice-dev-atlas/memory/MEMORY.md"))
            try writeText(#"{"type":"user","message":{"role":"user","content":"Implement WebTransport reconnect backoff for mobile clients"}}"#, to: tmp.appendingPathComponent(".claude/projects/-Users-alice-dev-atlas/sess-1.jsonl"))
            try writeText(#"{"type":"event_msg","payload":{"type":"user_message","message":"Audit OAuth token refresh flow on staging"}}"#, to: tmp.appendingPathComponent(".codex/sessions/2026/11/29/rollout-1.jsonl"))
            try writeSQLite(tmp.appendingPathComponent(".t3/userdata/statev2.sqlite"), sql: "CREATE TABLE threads (id TEXT PRIMARY KEY, title TEXT, branch TEXT, updated_at TEXT); INSERT INTO threads VALUES ('th1', 'Fix sync race condition', 'fix/sync', '2026-11-29T18:00:00Z');")
            try writeText(": 1:0;cargo test\n: 2:0;cargo build\n: 3:0;docker up\n: 4:0;docker ps\n: 5:0;gh auth login --with-token ghp_superSecretTokenShouldNeverLeak12345\n: 6:0;gh pr view 42\n", to: tmp.appendingPathComponent(".zsh_history"))
            let ai = MacContextScraper.collectAIAgentContext(homeDirectory: tmp, now: now)
            XCTAssertTrue(ai.contains { $0.title == "Claude Code Global Instructions" } && ai.contains { $0.title == "Claude Memory (atlas)" && $0.excerpt.contains("Tuesday morning") })
            XCTAssertTrue(ai.contains { $0.title == "Recent AI Coding & Research Sessions" && $0.excerpt.contains("WebTransport reconnect") && $0.excerpt.contains("OAuth token refresh") })
            XCTAssertTrue(ai.contains { $0.title == "Recent Active Threads (T3 Code)" && $0.excerpt.contains("Fix sync race condition") })
            let shell = ai.first { $0.title == "Developer & Shell Tools Used Recently" }
            XCTAssertTrue(shell?.excerpt.contains("cargo") == true && shell?.excerpt.contains("docker") == true && !ai.contains { $0.excerpt.contains("ghp_superSecretToken") })

            try writePlist(["vip1": ["Name": "Maria Rossi", "EmailAddresses": ["maria@example.com"]]], format: .xml, to: tmp.appendingPathComponent("Library/Mail/V10/MailData/VIPs.plist"))
            var c1 = DeviceContactPayload(name: "Coworker"); c1.emails = ["c@example.com"]
            var c2 = DeviceContactPayload(name: "Maria Rossi"); c2.emails = ["maria@example.com"]
            let ranked = MacContextScraper.rankContactsByInteraction([(100, c1), (10, c2)], messages: [], mail: [], calendar: nil, mailVIPs: MacContextScraper.collectAppleMailVIPs(homeDirectory: tmp))
            XCTAssertEqual(ranked.first?.name, "Maria Rossi"); XCTAssertTrue(ranked.first?.groups.contains("Mail VIP") == true)

            let vmDir = tmp.appendingPathComponent("Library/Group Containers/group.com.apple.VoiceMemos.shared/Recordings", isDirectory: true)
            try writeSQLite(vmDir.appendingPathComponent("CloudRecordings.db"), sql: "CREATE TABLE ZCLOUDRECORDING (ZCUSTOMLABEL TEXT, ZPATH TEXT, ZDATE REAL, ZDURATION REAL, ZEVICTIONDATE REAL); INSERT INTO ZCLOUDRECORDING VALUES ('Walk Idea', 'memo1.m4a', \(appleNow - 3600), 42.0, NULL);")
            let tsrp = Data(#"{"attributedString":{"runs":["Remember to book dentist appointment next week",{"timeRange":[0,4]}]}}"#.utf8)
            try writeData(Data(repeating: 0, count: 64) + be32(UInt32(8 + tsrp.count)) + Data("tsrp".utf8) + tsrp, to: vmDir.appendingPathComponent("memo1.m4a"))
            XCTAssertTrue(MacContextScraper.collectVoiceMemosTranscripts(homeDirectory: tmp, now: now).first?.excerpt.contains("dentist appointment") == true)

            try writeText("- TODO Renew passport before spring trip", to: tmp.appendingPathComponent("Documents/Logseq/journals/2026_11_29.md"))
            XCTAssertTrue(MacContextScraper.collectAdditionalKnowledgeNotes(homeDirectory: tmp, now: now).contains { $0.folder == "Logseq" && $0.excerpt.contains("Renew passport") })

            var sec1 = DeviceContextSectionsPayload(); sec1.profile = DeviceProfilePayload(); sec1.notes = [DeviceNotePayload(title: "N1", folder: "F", modifiedIso: "2026-11-29T00:00:00Z", excerpt: "Old")]
            var sec2 = sec1; sec2.notes = [DeviceNotePayload(title: "N1", folder: "F", modifiedIso: "2026-11-29T01:00:00Z", excerpt: "Updated")]
            let full = SyncDeviceContextPayload(deviceId: "mac-1", deviceName: "Mac", platform: "macos", osVersion: "26.4", contentHash: "h2", enabledSources: ["notes", "profile"], clearDisabled: true, sections: sec2)
            let delta = MacContextScraper.deltaPayload(from: full, currentHashes: MacContextScraper.computeSectionHashes(sections: sec2), previousHashes: MacContextScraper.computeSectionHashes(sections: sec1))
            XCTAssertNil(delta.sections.profile); XCTAssertNotNil(delta.sections.notes); XCTAssertFalse(delta.clearDisabled)
        }
    }

    // MARK: Fixture & Crypto Helpers

    private func withTempDir(_ body: (URL) throws -> Void) throws {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("tilo-mac-ctx-test-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true); defer { try? FileManager.default.removeItem(at: dir) }
        try body(dir)
    }
    private func writeText(_ text: String, to url: URL) throws {
        try FileManager.default.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
        try text.write(to: url, atomically: true, encoding: .utf8)
    }
    private func writeData(_ data: Data, to url: URL) throws {
        try FileManager.default.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true); try data.write(to: url)
    }
    private func writePlist(_ obj: Any, format: PropertyListSerialization.PropertyListFormat, to url: URL) throws {
        try writeData(try PropertyListSerialization.data(fromPropertyList: obj, format: format, options: 0), to: url)
    }
    private func writeSQLite(_ url: URL, sql: String, extra: ((OpaquePointer?) throws -> Void)? = nil) throws {
        try FileManager.default.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
        var db: OpaquePointer?; XCTAssertEqual(sqlite3_open(url.path, &db), SQLITE_OK); defer { sqlite3_close(db) }
        exec(db, sql); try extra?(db)
    }
    private func exec(_ db: OpaquePointer?, _ sql: String) {
        var err: UnsafeMutablePointer<CChar>?
        if sqlite3_exec(db, sql, nil, nil, &err) != SQLITE_OK { let m = err.map { String(cString: $0) } ?? ""; sqlite3_free(err); XCTFail("SQLite exec failed: \(m)") }
    }
    private func bindInsert(_ db: OpaquePointer?, _ sql: String, texts: [(Int32, String)] = [], blobs: [(Int32, Data)] = []) {
        var stmt: OpaquePointer?; XCTAssertEqual(sqlite3_prepare_v2(db, sql, -1, &stmt, nil), SQLITE_OK); defer { sqlite3_finalize(stmt) }
        let transient = unsafeBitCast(-1, to: sqlite3_destructor_type.self)
        for (i, t) in texts { sqlite3_bind_text(stmt, i, t, -1, transient) }
        for (i, b) in blobs { _ = b.withUnsafeBytes { sqlite3_bind_blob(stmt, i, $0.baseAddress, Int32(b.count), transient) } }
        XCTAssertEqual(sqlite3_step(stmt), SQLITE_DONE)
    }
    private func be32(_ v: UInt32) -> Data { var x = v.bigEndian; return Data(bytes: &x, count: 4) }
    private func le32(_ v: UInt32) -> Data { var x = v.littleEndian; return Data(bytes: &x, count: 4) }

    func testOOXMLDeckAndSpreadsheetExcerpts() throws {
        try withTempDir { tmp in
            let pptxURL = tmp.appendingPathComponent("Documents/Strategy/Q4-Board-Deck.pptx")
            try writeData(makeStoredZip([
                ("ppt/slides/slide1.xml", Data("<p:sld><a:t>Q4 Strategy</a:t><a:t>Expand enterprise pilots</a:t></p:sld>".utf8)),
                ("ppt/slides/slide2.xml", Data("<p:sld><a:t>Key Risk: Hiring senior infra lead</a:t></p:sld>".utf8)),
            ]), to: pptxURL)
            let pptxText = MacContextScraper.extractPPTXExcerpt(pptxURL)
            XCTAssertTrue(pptxText.contains("[S1]") && pptxText.contains("Q4 Strategy") && pptxText.contains("[S2]") && pptxText.contains("Hiring senior infra lead"))

            let xlsxURL = tmp.appendingPathComponent("Documents/Finance/Runway-2027.xlsx")
            try writeData(makeStoredZip([
                ("xl/workbook.xml", Data("<workbook><sheets><sheet name=\"Summary\" sheetId=\"1\"/><sheet name=\"Hiring Plan\" sheetId=\"2\"/></sheets></workbook>".utf8)),
                ("xl/sharedStrings.xml", Data("<sst><si><t>Quarterly Revenue</t></si><si><t>Net Burn</t></si><si><t>Runway Months</t></si></sst>".utf8)),
                ("xl/worksheets/sheet1.xml", Data("<worksheet><sheetData><row r=\"1\"><c r=\"A1\" t=\"s\"><v>0</v></c><c r=\"B1\"><v>640000</v></c></row><row r=\"2\"><c r=\"A2\" t=\"s\"><v>1</v></c><c r=\"B2\"><v>185000</v></c></row><row r=\"3\"><c r=\"A3\" t=\"s\"><v>2</v></c><c r=\"B3\"><v>22.7</v></c></row></sheetData></worksheet>".utf8)),
            ]), to: xlsxURL)
            let xlsxText = MacContextScraper.extractXLSXExcerpt(xlsxURL)
            XCTAssertTrue(xlsxText.contains("Summary") && xlsxText.contains("Hiring Plan") && xlsxText.contains("Quarterly Revenue: 640000") && xlsxText.contains("Runway Months: 22.70"))

            let files = MacContextScraper.collectFiles(homeDirectory: tmp)
            XCTAssertTrue(files.contains { $0.name == "Q4-Board-Deck.pptx" && $0.readmeExcerpt.contains("Expand enterprise pilots") })
            XCTAssertTrue(files.contains { $0.name == "Runway-2027.xlsx" && $0.readmeExcerpt.contains("640000") })
        }
    }

    func testEMLXFullBodyExtractionHandlesMultipartQuotedPrintableAndScrubsSecrets() throws {
        try withTempDir { tmp in
            let now = Date(), ts = Int64(now.timeIntervalSince1970 - 1800)
            let mailRoot = tmp.appendingPathComponent("Library/Mail", isDirectory: true)
            try writeSQLite(
                mailRoot.appendingPathComponent("V10/MailData/Envelope Index"),
                sql: """
                CREATE TABLE addresses (ROWID INTEGER PRIMARY KEY, comment TEXT, address TEXT);
                CREATE TABLE subjects (ROWID INTEGER PRIMARY KEY, subject TEXT);
                CREATE TABLE mailboxes (ROWID INTEGER PRIMARY KEY, url TEXT);
                CREATE TABLE summaries (ROWID INTEGER PRIMARY KEY, summary TEXT);
                CREATE TABLE messages (ROWID INTEGER PRIMARY KEY, sender INTEGER, subject INTEGER, mailbox INTEGER, summary INTEGER, date_received INTEGER, date_sent INTEGER, deleted INTEGER, read INTEGER, flagged INTEGER, flags INTEGER);
                INSERT INTO addresses VALUES (1, 'Board Counsel', 'counsel@firm.example');
                INSERT INTO subjects VALUES (1, 'Re: Series A Side Letter Redlines');
                INSERT INTO mailboxes VALUES (1, 'imap://acc/INBOX');
                INSERT INTO summaries VALUES (1, 'Short summary only');
                INSERT INTO messages VALUES (42, 1, 1, 1, 1, \(ts), \(ts), 0, 0, 1, 0);
                """
            )
            let rfc822 = """
            From: Board Counsel <counsel@firm.example>\r
            Subject: Re: Series A Side Letter Redlines\r
            Content-Type: multipart/alternative; boundary="b123"\r
            \r
            --b123\r
            Content-Type: text/plain; charset="utf-8"\r
            Content-Transfer-Encoding: quoted-printable\r
            \r
            Hi Alex,=0AWe reviewed section 4.2 and need sign-off on the $2.5M cap by Fr=\r
            iday.=0ADo not share key sk_live_abc12345678901234567890 externally.\r
            \r
            On Nov 28, 2026, Alex wrote:\r
            > Earlier quoted thread that should be trimmed.\r
            --b123--\r
            """
            let emlxContent = "\(rfc822.utf8.count)\n\(rfc822)<?xml version=\"1.0\"?><plist></plist>"
            try writeText(emlxContent, to: mailRoot.appendingPathComponent("V10/Acc/INBOX.mbox/Data/0/Messages/42.emlx"))

            let mail = MacContextScraper.collectMail(mailRootPath: mailRoot.path, now: now)
            let hit = try XCTUnwrap(mail.first { $0.senderAddress == "counsel@firm.example" })
            XCTAssertTrue(hit.snippet.contains("section 4.2") && hit.snippet.contains("$2.5M cap by Friday"), "got: \(hit.snippet)")
            XCTAssertFalse(hit.snippet.contains("Earlier quoted thread"))
            XCTAssertFalse(hit.snippet.contains("sk_live_abc12345678901234567890"))
        }
    }

    func testPaymentReceiptsFromNoreplySendersAreNeverDroppedAsBulkPromo() throws {
        try withTempDir { tmp in
            let now = Date(), ts = Int64(now.timeIntervalSince1970 - 3600)
            let mailRoot = tmp.appendingPathComponent("Library/Mail", isDirectory: true)
            try writeSQLite(
                mailRoot.appendingPathComponent("V10/MailData/Envelope Index"),
                sql: """
                CREATE TABLE addresses (ROWID INTEGER PRIMARY KEY, comment TEXT, address TEXT);
                CREATE TABLE subjects (ROWID INTEGER PRIMARY KEY, subject TEXT);
                CREATE TABLE mailboxes (ROWID INTEGER PRIMARY KEY, url TEXT);
                CREATE TABLE summaries (ROWID INTEGER PRIMARY KEY, summary TEXT);
                CREATE TABLE messages (ROWID INTEGER PRIMARY KEY, sender INTEGER, subject INTEGER, mailbox INTEGER, summary INTEGER, date_received INTEGER, date_sent INTEGER, deleted INTEGER, read INTEGER, flagged INTEGER, flags INTEGER);
                INSERT INTO addresses VALUES
                    (1, 'Vendor Billing', 'noreply@vendor.example'),
                    (2, 'Corporate Card', 'notifications@cardbank.example'),
                    (3, 'Promo Blast', 'newsletter@shop.example');
                INSERT INTO subjects VALUES
                    (1, 'Account update'),
                    (2, 'Card charged $45.00 at DesignCo'),
                    (3, 'Weekly Digest: 50% off winter sale');
                INSERT INTO mailboxes VALUES (1, 'imap://acc/INBOX');
                INSERT INTO summaries VALUES
                    (1, 'Thank you for your payment. Invoice paid in full.'),
                    (2, 'Your corporate card was charged $45.00. Transaction approved.'),
                    (3, 'Unsubscribe from our weekly newsletter.');
                INSERT INTO messages VALUES
                    (1, 1, 1, 1, 1, \(ts), \(ts), 0, 1, 0, 0),
                    (2, 2, 2, 1, 2, \(ts + 60), \(ts + 60), 0, 1, 0, 0),
                    (3, 3, 3, 1, 3, \(ts - 60), \(ts - 60), 0, 1, 0, 0);
                """
            )
            let mail = MacContextScraper.collectMail(mailRootPath: mailRoot.path, now: now)
            // Payment confirmations (via snippet or subject) MUST stay as high-value human/financial rows, never dropped.
            XCTAssertTrue(mail.contains { $0.senderAddress == "noreply@vendor.example" && $0.snippet.contains("Invoice paid") })
            XCTAssertTrue(mail.contains { $0.senderAddress == "notifications@cardbank.example" && $0.subject.contains("Card charged") })
        }
    }

    func testLongitudinal180dGitAnomalyMailMessagesCalendarAndTrackedDirtyBreakdown() throws {
        try withTempDir { tmp in
            let now = Date()
            let nowSec = now.timeIntervalSince1970
            let secDay = 86_400.0

            // 1. Git 180d weekly/monthly bucketing & steep anomaly drop-off diagnosis
            var burstTs: [Double] = []
            for i in 0..<28 { burstTs.append(nowSec - (14.5 + Double(i % 6)) * secDay) } // W-2: 28 commits ([14..21)d)
            for i in 0..<24 { burstTs.append(nowSec - (21.5 + Double(i % 6)) * secDay) } // W-3: 24 commits ([21..28)d)
            for i in 0..<18 { burstTs.append(nowSec - (7.5 + Double(i % 5)) * secDay) }  // W-1: 18 commits ([7..14)d)
            for i in 0..<4  { burstTs.append(nowSec - (1.0 + Double(i)) * secDay) }      // W0:  4 commits ([0..7)d)
            for i in 0..<10 { burstTs.append(nowSec - (100.0 + Double(i)) * secDay) }    // M-3: 10 commits
            let git1 = MacLongitudinalAnalyzer.analyzeGitTimestamps([("core-app", burstTs)], now: now)
            XCTAssertEqual(git1.totalWeekly[7], 4)
            XCTAssertEqual(git1.totalWeekly[6], 18)
            XCTAssertEqual(git1.totalWeekly[5], 28)
            XCTAssertEqual(git1.totalWeekly[4], 24)
            XCTAssertEqual(git1.repoArcs.first?.commits180d, burstTs.count)
            XCTAssertTrue(git1.sprintNote.contains("SHARP VELOCITY DROP-OFF / ANOMALY"), "got: \(git1.sprintNote)")

            // Sustained 2-week drop after heavy sprint -> distinct multi-week stall classification
            var slumpTs: [Double] = []
            for i in 0..<30 { slumpTs.append(nowSec - (23.0 + Double(i % 6)) * secDay) } // W-3: 30 commits
            for i in 0..<25 { slumpTs.append(nowSec - (16.0 + Double(i % 6)) * secDay) } // W-2: 25 commits
            for i in 0..<3  { slumpTs.append(nowSec - (9.0 + Double(i)) * secDay) }      // W-1: 3 commits
            for i in 0..<2  { slumpTs.append(nowSec - (1.0 + Double(i)) * secDay) }      // W0:  2 commits
            let git2 = MacLongitudinalAnalyzer.analyzeGitTimestamps([("core-app", slumpTs)], now: now)
            XCTAssertTrue(git2.sprintNote.contains("SUSTAINED 2-WEEK DROP-OFF / ANOMALY"), "got: \(git2.sprintNote)")

            // 2. Apple Mail 180d org lifecycle (0-30d vs 31-90d vs 91-180d)
            let mailRoot = tmp.appendingPathComponent("Library/Mail", isDirectory: true)
            let nowUnix = Int64(nowSec)
            let d10 = nowUnix - 10 * 86_400
            let d55 = nowUnix - 55 * 86_400
            let d120 = nowUnix - 120 * 86_400
            try writeSQLite(
                mailRoot.appendingPathComponent("V10/MailData/Envelope Index"),
                sql: """
                CREATE TABLE addresses (ROWID INTEGER PRIMARY KEY, address TEXT);
                CREATE TABLE mailboxes (ROWID INTEGER PRIMARY KEY, url TEXT);
                CREATE TABLE messages (ROWID INTEGER PRIMARY KEY, sender INTEGER, mailbox INTEGER, date_received INTEGER, deleted INTEGER);
                INSERT INTO mailboxes VALUES (1, 'imap://a/INBOX'), (2, 'imap://a/Junk');
                INSERT INTO addresses VALUES
                    (1, 'founder@newpartner.io'),
                    (2, 'lead@dormantvc.vc'),
                    (3, 'noreply@spam.example');
                INSERT INTO messages VALUES
                    (1, 1, 1, \(d10), 0), (2, 1, 1, \(d10 - 60), 0), (3, 1, 1, \(d10 - 120), 0), (4, 1, 1, \(d10 - 180), 0), (5, 1, 1, \(d10 - 240), 0),
                    (6, 2, 1, \(d55), 0), (7, 2, 1, \(d55 - 60), 0), (8, 2, 1, \(d55 - 120), 0), (9, 2, 1, \(d120), 0), (10, 2, 1, \(d120 - 60), 0), (11, 2, 1, \(d120 - 120), 0),
                    (12, 3, 1, \(d10), 0), (13, 3, 1, \(d10 - 60), 0), (14, 3, 1, \(d10 - 120), 0);
                """
            )
            let mailArcs = MacLongitudinalAnalyzer.analyzeMail180d(mailRootPath: mailRoot.path, now: now)
            let partnerArc = try XCTUnwrap(mailArcs.first { $0.domain == "newpartner.io" })
            XCTAssertEqual(partnerArc.recent30d, 5)
            let dormantArc = try XCTUnwrap(mailArcs.first { $0.domain == "dormantvc.vc" })
            XCTAssertEqual(dormantArc.recent30d, 0)
            XCTAssertEqual(dormantArc.mid31to90d, 3)
            XCTAssertEqual(dormantArc.old91to180d, 3)
            XCTAssertNil(mailArcs.first { $0.domain == "spam.example" })

            // 3. Messages 180d velocity cooling & reply-latency widening
            let appleNow = nowSec - 978_307_200
            let chatDB = tmp.appendingPathComponent("chat.db")
            var msgRows: [String] = []
            var joinRows: [String] = []
            var mid = 1
            // Baseline (45-120d ago): fast 10m replies across 4 exchanges
            for i in 0..<4 {
                let tThem = Int64((appleNow - (50.0 + Double(i) * 15.0) * secDay) * 1_000_000_000)
                let tMe = tThem + Int64(10 * 60 * 1_000_000_000) // +10 mins
                msgRows.append("(\(mid), \(tThem), 0)"); joinRows.append("(1, \(mid))"); mid += 1
                msgRows.append("(\(mid), \(tMe), 1)"); joinRows.append("(1, \(mid))"); mid += 1
            }
            // Recent (1-20d ago): slow 120m replies across 3 exchanges
            for i in 0..<3 {
                let tThem = Int64((appleNow - (3.0 + Double(i) * 6.0) * secDay) * 1_000_000_000)
                let tMe = tThem + Int64(120 * 60 * 1_000_000_000) // +120 mins
                msgRows.append("(\(mid), \(tThem), 0)"); joinRows.append("(1, \(mid))"); mid += 1
                msgRows.append("(\(mid), \(tMe), 1)"); joinRows.append("(1, \(mid))"); mid += 1
            }
            try writeSQLite(
                chatDB,
                sql: """
                CREATE TABLE chat (ROWID INTEGER PRIMARY KEY, display_name TEXT, chat_identifier TEXT, style INTEGER);
                CREATE TABLE message (ROWID INTEGER PRIMARY KEY, date INTEGER, is_from_me INTEGER);
                CREATE TABLE chat_message_join (chat_id INTEGER, message_id INTEGER);
                INSERT INTO chat VALUES (1, 'Co-Founder', '+491701234567', 45);
                INSERT INTO message VALUES \(msgRows.joined(separator: ", "));
                INSERT INTO chat_message_join VALUES \(joinRows.joined(separator: ", "));
                """
            )
            let msgArcs = MacLongitudinalAnalyzer.analyzeMessages180d(messagesDBPath: chatDB.path, whatsAppDBPath: tmp.appendingPathComponent("missing.sqlite").path, now: now)
            let cf = try XCTUnwrap(msgArcs.first { $0.name == "Co-Founder" })
            XCTAssertEqual(cf.baselineMedianReplyMins, 10)
            XCTAssertEqual(cf.recentMedianReplyMins, 120)

            // 4. Calendar 180d monthly hours & faded recurring sync detection
            let iso = ISO8601DateFormatter()
            var cal = DeviceCalendarPayload()
            cal.calendars = ["Work"]
            cal.events = [
                DeviceCalendarEventPayload(title: "Weekly Advisor Sync", calendar: "Work", startIso: iso.string(from: now.addingTimeInterval(-60 * secDay)), endIso: iso.string(from: now.addingTimeInterval(-60 * secDay + 3600)), allDay: false, recurring: true, location: "", attendees: ["Advisor"], notesExcerpt: ""),
                DeviceCalendarEventPayload(title: "Weekly Advisor Sync", calendar: "Work", startIso: iso.string(from: now.addingTimeInterval(-53 * secDay)), endIso: iso.string(from: now.addingTimeInterval(-53 * secDay + 3600)), allDay: false, recurring: true, location: "", attendees: ["Advisor"], notesExcerpt: ""),
                DeviceCalendarEventPayload(title: "Active Standup", calendar: "Work", startIso: iso.string(from: now.addingTimeInterval(-40 * secDay)), endIso: iso.string(from: now.addingTimeInterval(-40 * secDay + 1800)), allDay: false, recurring: true, location: "", attendees: ["Team"], notesExcerpt: ""),
                DeviceCalendarEventPayload(title: "Active Standup", calendar: "Work", startIso: iso.string(from: now.addingTimeInterval(2 * secDay)), endIso: iso.string(from: now.addingTimeInterval(2 * secDay + 1800)), allDay: false, recurring: true, location: "", attendees: ["Team"], notesExcerpt: ""),
            ]
            let (calMonths, faded) = MacLongitudinalAnalyzer.analyzeCalendar180d(calendar: cal, now: now)
            XCTAssertFalse(calMonths.isEmpty)
            XCTAssertTrue(faded.contains { $0.contains("Weekly Advisor Sync") })
            XCTAssertFalse(faded.contains { $0.contains("Active Standup") })

            // 5. Git tracked vs untracked dirty breakdown in MacProjectScanner + multi-author analyze()
            let repoDir = tmp.appendingPathComponent("sample-repo", isDirectory: true)
            try FileManager.default.createDirectory(at: repoDir, withIntermediateDirectories: true)
            func runGit(_ args: [String]) {
                let p = Process()
                p.executableURL = URL(fileURLWithPath: "/usr/bin/git")
                p.arguments = ["-C", repoDir.path] + args
                p.environment = ["PATH": "/usr/bin:/bin", "GIT_AUTHOR_NAME": "Alice", "GIT_AUTHOR_EMAIL": "alice@example.com", "GIT_COMMITTER_NAME": "Alice", "GIT_COMMITTER_EMAIL": "alice@example.com"]
                try? p.run(); p.waitUntilExit()
                XCTAssertEqual(p.terminationStatus, 0, "git \(args.joined(separator: " ")) failed")
            }
            runGit(["init", "-q"])
            try writeText("v1\n", to: repoDir.appendingPathComponent("tracked.txt"))
            runGit(["add", "tracked.txt"])
            runGit(["commit", "-q", "-m", "initial commit"])
            // Modify 1 tracked file + create 2 untracked files
            try writeText("v2\nchanged line\n", to: repoDir.appendingPathComponent("tracked.txt"))
            try writeText("scratch 1\n", to: repoDir.appendingPathComponent("untracked1.txt"))
            try writeText("scratch 2\n", to: repoDir.appendingPathComponent("untracked2.txt"))

            let proj = MacProjectScanner.inspectFolder(repoDir, homeDirectory: tmp, runGitCLI: true)
            XCTAssertEqual(proj.dirtyFiles, 3)
            let opsLine = try XCTUnwrap(proj.recentCommits.first { $0.hasPrefix("[git-ops:") })
            XCTAssertTrue(opsLine.contains("dirty=3 (1 tracked, 2 untracked)"), "got: \(opsLine)")
            XCTAssertTrue(opsLine.contains("diff:"), "got: \(opsLine)")
        }
    }

    func testCaffeinatedScreenTimeTrimmingAndAIUsageTelemetry() throws {
        try withTempDir { tmp in
            let now = Date()
            let appleNow = now.timeIntervalSince1970 - 978_307_200

            // 1. Caffeinated knowledgeC.db: 3 overnight 9-hour Safari spans (screen stays backlit!) + 1 normal 15m Xcode span + 1 locked 3h Mail span
            let kdb = tmp.appendingPathComponent("knowledgeC.db")
            try writeSQLite(
                kdb,
                sql: """
                CREATE TABLE ZOBJECT (ZSTREAMNAME TEXT, ZVALUESTRING TEXT, ZVALUEINTEGER INTEGER, ZSTARTDATE REAL, ZENDDATE REAL);
                INSERT INTO ZOBJECT VALUES
                    ('/app/usage', 'com.apple.Safari', 0, \(appleNow - 3 * 86_400), \(appleNow - 3 * 86_400 + 9 * 3600)),
                    ('/app/usage', 'com.apple.Safari', 0, \(appleNow - 2 * 86_400), \(appleNow - 2 * 86_400 + 9 * 3600)),
                    ('/app/usage', 'com.apple.Safari', 0, \(appleNow - 1 * 86_400), \(appleNow - 1 * 86_400 + 9 * 3600)),
                    ('/app/usage', 'com.apple.dt.Xcode', 0, \(appleNow - 4000), \(appleNow - 3100)),
                    ('/app/usage', 'com.apple.mail', 0, \(appleNow - 20_000), \(appleNow - 9_200)),
                    ('/device/isLocked', '', 1, \(appleNow - 20_000), \(appleNow - 9_200));
                """
            )
            let apps = MacContextScraper.collectApps(applicationDirectories: [], knowledgeDBPath: kdb.path, now: now)
            let safari = try XCTUnwrap(apps.apps.first { $0.bundleId == "com.apple.Safari" })
            // 3 x 9h overnight spans (1,620 raw mins!) MUST be trimmed to 3 x 20m = 60 mins!
            XCTAssertEqual(safari.minutes30d, 60)
            // Locked Mail span MUST be fully subtracted (0 mins / absent)
            XCTAssertNil(apps.apps.first { $0.bundleId == "com.apple.mail" })
            // Normal 15m Xcode span preserved intact
            XCTAssertEqual(apps.apps.first { $0.bundleId == "com.apple.dt.Xcode" }?.minutes30d, 15)

            let health = MacContextScraper.inspectScreenTimeHealth(knowledgeDBPath: kdb.path, now: now)
            XCTAssertTrue(health.appearsCaffeinated)
            XCTAssertEqual(health.trimmedIdleSpanCount, 3)
            XCTAssertEqual(health.topIdleApp, "Safari")
            XCTAssertGreaterThan(health.trimmedIdleHours, 25.0)
            XCTAssertEqual(health.appSwitchHours30d.count, 24)

            // 2. AI / LLM Usage Telemetry across Claude Code, Codex, Antigravity & T3 Code (zero double-counting!)
            let iso = ISO8601DateFormatter()
            let tRecent = iso.string(from: now.addingTimeInterval(-2 * 3600))
            let tPrevW = iso.string(from: now.addingTimeInterval(-10 * 86_400))

            // Claude Code JSONL: 1 human prompt + 1 tool_result (ignored) + 3 streaming chunks sharing ONE message.id (must dedupe to 45k, NOT 135k!)
            let claudeJSONL = """
            {"type":"user","timestamp":"\(tRecent)","message":{"role":"user","content":"Refactor auth layer"}}
            {"type":"user","timestamp":"\(tRecent)","message":{"role":"user","content":[{"type":"tool_result","content":"ok"}]}}
            {"type":"assistant","timestamp":"\(tRecent)","message":{"id":"msg_dup_1","role":"assistant","model":"claude-opus-5-5","usage":{"input_tokens":1200,"cache_read_input_tokens":50000,"cache_creation_input_tokens":3000,"output_tokens":12000}}}
            {"type":"assistant","timestamp":"\(tRecent)","message":{"id":"msg_dup_1","role":"assistant","model":"claude-opus-5-5","usage":{"input_tokens":1200,"cache_read_input_tokens":50000,"cache_creation_input_tokens":3000,"output_tokens":45000}}}
            {"type":"assistant","timestamp":"\(tRecent)","message":{"id":"msg_dup_1","role":"assistant","model":"claude-opus-5-5","usage":{"input_tokens":1200,"cache_read_input_tokens":50000,"cache_creation_input_tokens":3000,"output_tokens":45000}}}
            """
            try writeText(claudeJSONL, to: tmp.appendingPathComponent(".claude/projects/demo/s1.jsonl"))

            // Claude Code nested subagent JSONL (depth 4): user prompt must NOT count as direct human prompt, assistant tokens MUST count!
            let claudeSubJSONL = """
            {"type":"user","isSidechain":true,"timestamp":"\(tRecent)","message":{"role":"user","content":"Subagent task"}}
            {"type":"assistant","isSidechain":true,"timestamp":"\(tRecent)","message":{"id":"msg_sub_1","role":"assistant","model":"claude-opus-5-5","usage":{"input_tokens":500,"cache_read_input_tokens":10000,"cache_creation_input_tokens":0,"output_tokens":5000}}}
            """
            try writeText(claudeSubJSONL, to: tmp.appendingPathComponent(".claude/projects/demo/s1/subagents/agent-1.jsonl"))

            // Codex JSONL: 1 user prompt + 1 token_usage_record in W-1
            let codexJSONL = """
            {"type":"response_item","timestamp":"\(tPrevW)","payload":{"type":"message","role":"user","content":"Fix sync"}}
            {"type":"token_usage_record","timestamp":"\(tPrevW)","payload":{"usage":{"input_tokens":20000,"cached_input_tokens":15000,"output_tokens":8000,"reasoning_output_tokens":2000}}}
            """
            try writeText(codexJSONL, to: tmp.appendingPathComponent(".codex/sessions/2026/11/20/rollout-1.jsonl"))

            // Antigravity transcript.jsonl: 1 USER_INPUT + 1 PLANNER_RESPONSE
            let agJSONL = """
            {"type":"USER_INPUT","source":"USER_EXPLICIT","created_at":"\(tRecent)","content":"Audit context"}
            {"type":"PLANNER_RESPONSE","source":"MODEL","created_at":"\(tRecent)","model":"gemini-4-neon","input_tokens":30000,"cache_read_tokens":25000,"output_tokens":15000}
            """
            try writeText(agJSONL, to: tmp.appendingPathComponent(".t3/userdata/providers/antigravity/p1/brain/c1/.system_generated/logs/transcript.jsonl"))

            // T3 Code SQLite: 1 antigravity turn (must be skipped to avoid double-counting!) + 1 `pi` turn (must be counted!) + runs/subagents/edits
            try writeSQLite(
                tmp.appendingPathComponent(".t3/userdata/statev2.sqlite"),
                sql: """
                CREATE TABLE orchestration_v2_projection_runs (run_id TEXT, requested_at TEXT);
                CREATE TABLE orchestration_v2_projection_subagents (subagent_id TEXT, started_at TEXT);
                CREATE TABLE orchestration_v2_projection_turn_items (turn_item_id TEXT, type TEXT, updated_at TEXT);
                CREATE TABLE orchestration_v2_projection_provider_threads (provider_thread_id TEXT, provider TEXT);
                CREATE TABLE orchestration_v2_projection_provider_turns (provider_turn_id TEXT, provider_thread_id TEXT, started_at TEXT, completed_at TEXT, payload_json TEXT);
                INSERT INTO orchestration_v2_projection_runs VALUES ('r1', '\(tRecent)'), ('r2', '\(tRecent)');
                INSERT INTO orchestration_v2_projection_subagents VALUES ('sa1', '\(tRecent)');
                INSERT INTO orchestration_v2_projection_turn_items VALUES ('i1', 'file_change', '\(tRecent)'), ('i2', 'command_execution', '\(tRecent)'), ('i3', 'command_execution', '\(tRecent)');
                INSERT INTO orchestration_v2_projection_provider_threads VALUES ('pt1', 'antigravity'), ('pt2', 'pi');
                INSERT INTO orchestration_v2_projection_provider_turns VALUES
                    ('t1', 'pt1', '\(tRecent)', '\(tRecent)', '{"turnTokenUsage":{"inputTokens":999999,"outputTokens":999999}}'),
                    ('t2', 'pt2', '\(tRecent)', '\(tRecent)', '{"model":"google/gemini-4-neon","tokenUsage":{"inputTokens":5000,"cachedInputTokens":1000,"outputTokens":4000}}');
                """
            )

            let ai = MacAIUsageAnalyzer.analyze(homeDirectory: tmp, now: now)
            XCTAssertEqual(ai.total30dHumanPrompts, 4) // Claude main(1) + Codex(1) + Antigravity(1) + T3/pi(1) — subagent dispatch excluded!
            XCTAssertEqual(ai.total30dAgentTurns, 5)   // Claude main(1 deduped) + Claude sub(1) + Codex(1) + Antigravity(1) + T3/pi(1)
            // Output: Claude main(45k deduped) + Claude sub(5k) + Codex(8k+2k=10k) + Antigravity(15k) + T3/pi(4k) = 79,000
            XCTAssertEqual(ai.total30dOutputTokens, 79_000)
            XCTAssertEqual(ai.weeklyOutputTokensLast8[7], 69_000) // W0: Claude(50k) + AG(15k) + pi(4k)
            XCTAssertEqual(ai.weeklyOutputTokensLast8[6], 10_000) // W-1: Codex(10k)
            XCTAssertEqual(ai.orchestratorRuns30d, 2)
            XCTAssertEqual(ai.orchestratorSubagents30d, 1)
            XCTAssertEqual(ai.orchestratorFileChanges30d, 1)
            XCTAssertEqual(ai.orchestratorCommands30d, 2)

            let formatted = MacAIUsageAnalyzer.formatSummaryLines(ai, gitWeeklyLast8: [0, 0, 0, 20, 20, 20, 20, 2]).joined(separator: "\n")
            XCTAssertTrue(formatted.contains("79.0K output tokens"), "got: \(formatted)")
            XCTAssertTrue(formatted.contains("Claude Code") && formatted.contains("Antigravity") && formatted.contains("Codex") && formatted.contains("T3/pi"))
            XCTAssertTrue(formatted.contains("AI-vs-Git Production Cross-Check"))
        }
    }

    func testCompanySignalExtractorMapsGitOwnershipOrgGraphRitualsToolstackAndGoalDocs() throws {
        try withTempDir { tmp in
            // 1. Multi-author temp Git repo with distinct code-area ownership
            let repoDir = tmp.appendingPathComponent("acme-platform", isDirectory: true)
            try FileManager.default.createDirectory(at: repoDir, withIntermediateDirectories: true)
            func runGit(_ args: [String], name: String = "Alice Founder", email: String = "alice@acme.io") {
                let p = Process()
                p.executableURL = URL(fileURLWithPath: "/usr/bin/git")
                p.arguments = ["-C", repoDir.path] + args
                p.environment = ["PATH": "/usr/bin:/bin", "GIT_AUTHOR_NAME": name, "GIT_AUTHOR_EMAIL": email, "GIT_COMMITTER_NAME": name, "GIT_COMMITTER_EMAIL": email]
                try? p.run(); p.waitUntilExit()
                XCTAssertEqual(p.terminationStatus, 0)
            }
            runGit(["init", "-q"])
            try writeText("fn main() {}\n", to: repoDir.appendingPathComponent("crates/server/main.rs"))
            runGit(["add", "."])
            runGit(["commit", "-q", "-m", "init server"], name: "Alice Founder", email: "alice@acme.io")
            try writeText("export const App = () => null;\n", to: repoDir.appendingPathComponent("apps/web/index.ts"))
            runGit(["add", "."])
            runGit(["commit", "-q", "-m", "add web app"], name: "Bob Engineer", email: "bob@acme.io")
            try writeText("// bot bump\n", to: repoDir.appendingPathComponent("apps/web/bump.ts"))
            runGit(["add", "."])
            runGit(["commit", "-q", "-m", "bump"], name: "dependabot[bot]", email: "dependabot[bot]@users.noreply.github.com")

            let proj = MacProjectScanner.inspectFolder(repoDir, homeDirectory: tmp, runGitCLI: true)

            // 2. Synthetic sections with work domain, internal vs external orgs, recurring rituals, SaaS stack & goal docs
            var sections = DeviceContextSectionsPayload()
            var prof = DeviceProfilePayload()
            prof.emails = ["alice@acme.io", "alice.personal@gmail.com"]
            prof.gitEmail = "alice@acme.io"
            prof.organization = "Acme"
            sections.profile = prof

            sections.mail = [
                DeviceMailThreadPayload(sender: "Bob Engineer", senderAddress: "bob@acme.io", subject: "Release blocker", mailbox: "INBOX", dateIso: "2026-11-29T10:00:00Z", count30d: 8, snippet: "Need sign-off"),
                DeviceMailThreadPayload(sender: "Dana Partner", senderAddress: "dana@bigclient.com", subject: "Pilot pricing", mailbox: "INBOX", dateIso: "2026-11-28T10:00:00Z", count30d: 5, snippet: "Ready for pilot"),
            ]
            var cal = DeviceCalendarPayload()
            cal.events = [
                DeviceCalendarEventPayload(title: "Weekly Product Standup", calendar: "Work", startIso: "2026-11-24T09:00:00Z", endIso: "2026-11-24T09:30:00Z", allDay: false, recurring: true, location: "", attendees: ["bob@acme.io", "carol@acme.io"], notesExcerpt: ""),
                DeviceCalendarEventPayload(title: "Weekly Product Standup", calendar: "Work", startIso: "2026-12-01T09:00:00Z", endIso: "2026-12-01T09:30:00Z", allDay: false, recurring: true, location: "", attendees: ["bob@acme.io", "carol@acme.io"], notesExcerpt: ""),
                DeviceCalendarEventPayload(title: "Design Partner Review", calendar: "Work", startIso: "2026-12-02T14:00:00Z", endIso: "2026-12-02T14:45:00Z", allDay: false, recurring: false, location: "", attendees: ["dana@bigclient.com"], notesExcerpt: ""),
            ]
            sections.calendar = cal

            var browsing = DeviceBrowsingPayload()
            browsing.topDomains = [
                DeviceDomainVisitPayload(domain: "linear.app", visitCount: 40, browser: "Safari"),
                DeviceDomainVisitPayload(domain: "figma.com", visitCount: 25, browser: "Safari"),
                DeviceDomainVisitPayload(domain: "dashboard.stripe.com", visitCount: 10, browser: "Safari"),
            ]
            sections.browsing = browsing
            sections.files = [
                DeviceFileProjectPayload(name: "Q1-2027-Roadmap-OKRs.pptx", kind: "document", folder: "Documents/Strategy", modifiedIso: "2026-11-29T12:00:00Z", detail: "pptx", branch: "", remoteUrl: "", stack: [], dirtyFiles: 0, unpushedCommits: 0, cleanFileCount: 0, cleanBytes: 0, readmeExcerpt: "Launch v1 paid tier", recentCommits: [], localPath: ""),
            ]
            sections.notes = [
                DeviceNotePayload(title: "2027 Hiring & Revenue Goals", folder: "Work", modifiedIso: "2026-11-29T12:00:00Z", excerpt: "Hit 10 design partners"),
            ]

            let report = MacCompanySignalExtractor.analyze(sections: sections, projects: [proj], runGitCLI: true)
            XCTAssertEqual(report.primaryWorkDomains, ["acme.io"])
            let ownership = try XCTUnwrap(report.repoOwnership.first { $0.repoName == "acme-platform" })
            // dependabot[bot] MUST be excluded -> 2 human contributors only!
            XCTAssertEqual(ownership.totalCommits180d, 2)
            XCTAssertEqual(ownership.contributors.count, 2)
            XCTAssertTrue(ownership.contributors.contains { $0.email == "alice@acme.io" && $0.topAreas.contains("crates/server") })
            XCTAssertTrue(ownership.contributors.contains { $0.email == "bob@acme.io" && $0.topAreas.contains("apps/web") })
            XCTAssertTrue(report.internalTeam.contains { $0.email == "bob@acme.io" })
            XCTAssertTrue(report.internalTeam.contains { $0.email == "carol@acme.io" })
            XCTAssertTrue(report.externalOrgs.contains { $0.domain == "bigclient.com" && $0.mailTouches >= 5 && $0.calendarTouches == 1 })
            XCTAssertTrue(report.recurringRituals.contains { $0.contains("Weekly Product Standup") })
            XCTAssertTrue(report.toolstackByCategory["Issue & Project Tracking"]?.contains("Linear") == true)
            XCTAssertTrue(report.toolstackByCategory["Design & Product"]?.contains("Figma") == true)
            XCTAssertTrue(report.toolstackByCategory["Finance, Legal & HR"]?.contains("Stripe") == true)
            XCTAssertTrue(report.goalBearingArtifacts.contains { $0.contains("Q1-2027-Roadmap-OKRs.pptx") })
            XCTAssertTrue(report.goalBearingArtifacts.contains { $0.contains("2027 Hiring & Revenue Goals") })
            XCTAssertTrue(report.formattedPromptBlock.contains("Deterministic Company, Team, Ownership & Toolstack Pre-Signals"))
        }
    }

    func testAIChatExtractorReadsClaudeCodexAntigravityAndFiltersNoise() throws {
        try withTempDir { tmp in
            let now = Date()
            let iso = ISO8601DateFormatter()
            let ts1 = iso.string(from: now.addingTimeInterval(-3600))
            let ts2 = iso.string(from: now.addingTimeInterval(-7200))

            // Claude Code: 1 strategic message + 1 short "restart" (dropped) + 1 tool_result (dropped) + 1 sidechain (dropped) + secret scrubbed
            let claudeLog = """
            {"type":"user","timestamp":"\(ts1)","message":{"role":"user","content":"restart"}}
            {"type":"user","timestamp":"\(ts1)","message":{"role":"user","content":[{"type":"tool_result","content":"This is a long tool result message that should never be treated as human input."}]}}
            {"type":"user","isSidechain":true,"timestamp":"\(ts1)","message":{"role":"user","content":"Sidechain subagent prompt that is long enough to pass length checks if not filtered out."}}
            {"type":"user","timestamp":"\(ts1)","message":{"role":"user","content":"Our Q1 company goal is shipping the beta to five design partners before expanding the sales team, never share sk-ant-api03-example1234567890abcdef."}}
            """
            try writeText(claudeLog, to: tmp.appendingPathComponent(".claude/projects/-Users-alice-dev-acme/session1.jsonl"))

            // Codex: 1 strategic message
            let codexLog = """
            {"type":"event_msg","timestamp":"\(ts2)","payload":{"type":"user_message","message":"Bob owns the web frontend while Carol runs infrastructure deployments, and we need a release agent to coordinate weekly builds."}}
            """
            try writeText(codexLog, to: tmp.appendingPathComponent(".codex/sessions/2026/12/01/rollout-1.jsonl"))

            // Antigravity: 1 USER_EXPLICIT wrapped in <t3_code_instructions> + <user_request>
            let agWrapped = "<t3_code_instructions>System harness rules</t3_code_instructions><user_request>We have 28 leads in our CRM and zero paying customers right now because we have no sellable product yet, so our top priority is MVP readiness.</user_request><runtime_info>info</runtime_info>"
            let agData = try JSONSerialization.data(withJSONObject: [
                "type": "USER_INPUT",
                "source": "USER_EXPLICIT",
                "created_at": ts1,
                "content": agWrapped,
            ])
            try writeData(agData + Data("\n".utf8), to: tmp.appendingPathComponent(".t3/userdata/providers/antigravity/u1/brain/c1/.system_generated/logs/transcript.jsonl"))

            let candidates = MacAIChatExtractor.extractCandidates(homeDirectory: tmp, lookbackDays: 90, now: now)
            XCTAssertEqual(candidates.count, 3)
            let claudeHit = try XCTUnwrap(candidates.first { $0.source == "Claude Code" })
            XCTAssertTrue(claudeHit.fullScrubbedText.contains("five design partners"))
            XCTAssertFalse(claudeHit.fullScrubbedText.contains("sk-ant-api03"))
            XCTAssertEqual(claudeHit.contentHash.count, 64)

            let codexHit = try XCTUnwrap(candidates.first { $0.source == "Codex" })
            XCTAssertTrue(codexHit.fullScrubbedText.contains("Carol runs infrastructure"))

            let agHit = try XCTUnwrap(candidates.first { $0.source == "Antigravity" })
            XCTAssertTrue(agHit.fullScrubbedText.contains("28 leads in our CRM"))
            XCTAssertFalse(agHit.fullScrubbedText.contains("t3_code_instructions"))
            XCTAssertFalse(agHit.fullScrubbedText.contains("runtime_info"))
        }
    }

    func testZeroSetupMailOwnEmailDiscoveryArchiveDateSentAndByteBudgetPreservation() throws {
        try withTempDir { tmp in
            let now = Date(), ts = Int64(now.timeIntervalSince1970 - 3600)
            let mailRoot = tmp.appendingPathComponent("Library/Mail", isDirectory: true)
            // Note: ownEmails is passed EMPTY; collector must auto-discover alex@northstar.example
            // from the Sent mailbox and classify the archived outbound reply (with date_received = 0!)
            // as direction == "outbound" instead of dropping or misclassifying it!
            try writeSQLite(
                mailRoot.appendingPathComponent("V10/MailData/Envelope Index"),
                sql: """
                CREATE TABLE addresses (ROWID INTEGER PRIMARY KEY, comment TEXT, address TEXT);
                CREATE TABLE subjects (ROWID INTEGER PRIMARY KEY, subject TEXT);
                CREATE TABLE mailboxes (ROWID INTEGER PRIMARY KEY, url TEXT);
                CREATE TABLE summaries (ROWID INTEGER PRIMARY KEY, summary TEXT);
                CREATE TABLE recipients (ROWID INTEGER PRIMARY KEY, message INTEGER, address INTEGER);
                CREATE TABLE messages (ROWID INTEGER PRIMARY KEY, sender INTEGER, subject INTEGER, mailbox INTEGER, summary INTEGER, date_received INTEGER, date_sent INTEGER, deleted INTEGER, read INTEGER, flagged INTEGER, flags INTEGER);
                INSERT INTO addresses VALUES
                    (1, 'Alex Rivera', 'alex@northstar.example'),
                    (2, 'PayGate Support', 'onboarding@paygate.example'),
                    (3, 'Dana Partner', 'dana@bigclient.example');
                INSERT INTO subjects VALUES
                    (1, 'Earlier Sent Check-in'),
                    (2, 'PayGate KYC Docs'),
                    (3, 'Re: PayGate KYC Docs');
                INSERT INTO mailboxes VALUES
                    (1, 'imap://acc/Sent%20Messages'),
                    (2, 'imap://acc/INBOX'),
                    (3, 'imap://acc/%5BGmail%5D/All%20Mail');
                INSERT INTO summaries VALUES
                    (1, 'Checking in'),
                    (2, 'Please send your incorporation certificate'),
                    (3, 'Attached the certificate, waiting on your review');
                INSERT INTO recipients VALUES (1, 10, 3), (2, 12, 2);
                INSERT INTO messages VALUES
                    (10, 1, 1, 1, 1, \(ts - 7200), \(ts - 7200), 0, 1, 0, 0),
                    (11, 2, 2, 2, 2, \(ts - 1800), \(ts - 1800), 0, 1, 0, 0),
                    (12, 1, 3, 3, 3, 0, \(ts - 600), 0, 1, 0, 0);
                """
            )
            let mail = MacContextScraper.collectMail(mailRootPath: mailRoot.path, ownEmails: [], now: now)
            let archivedReply = try XCTUnwrap(mail.first { $0.subject == "Re: PayGate KYC Docs" })
            XCTAssertEqual(archivedReply.direction, "outbound")
            XCTAssertEqual(archivedReply.senderAddress, "onboarding@paygate.example")
            XCTAssertTrue(archivedReply.mailbox.contains("[outbound]"))

            // Calendar participant formatting preserves both display name and email address for entity mastering.
            XCTAssertEqual(
                MacContextScraper.formatCalendarParticipant(name: "Dana Partner", mailtoURL: "mailto:Dana@BigClient.example"),
                "Dana Partner <dana@bigclient.example>"
            )
            XCTAssertEqual(
                MacContextScraper.formatCalendarParticipant(name: "dana@bigclient.example", mailtoURL: "mailto:dana@bigclient.example"),
                "dana@bigclient.example"
            )

            // Byte budget shrinks large mail bodies BEFORE ever dropping thread rows!
            var sections = DeviceContextSectionsPayload()
            sections.mail = (0..<40).map { i in
                DeviceMailThreadPayload(
                    sender: "Person \(i)",
                    senderAddress: "p\(i)@acme.example",
                    subject: "Thread \(i)",
                    mailbox: "INBOX",
                    dateIso: "2026-12-01T10:00:00Z",
                    count30d: 1,
                    snippet: "Short preview \(i)",
                    direction: i % 2 == 0 ? "inbound" : "outbound",
                    body: String(repeating: "Detailed message body content. ", count: 60)
                )
            }
            MacContextScraper.enforceSectionByteBudgets(&sections, maxBytesPerSection: 14_000)
            let kept = try XCTUnwrap(sections.mail)
            XCTAssertEqual(kept.count, 40, "enforceSectionByteBudgets should shrink bodies before dropping mail rows")
        }
    }

    private func makeStoredZip(_ entries: [(String, Data)]) -> Data {
        func le16(_ v: UInt16) -> Data { var x = v.littleEndian; return Data(bytes: &x, count: 2) }
        var body = Data(), central = Data()
        for (name, payload) in entries {
            let nameData = Data(name.utf8), offset = UInt32(body.count), len = UInt32(payload.count)
            let nameLen = le16(UInt16(nameData.count)), zero16 = le16(0), zero32 = le32(0), len32 = le32(len)
            for chunk in [le32(0x0403_4b50), le16(20), zero16, zero16, zero16, zero16, zero32, len32, len32, nameLen, zero16, nameData, payload] {
                body.append(chunk)
            }
            for chunk in [le32(0x0201_4b50), le16(20), le16(20), zero16, zero16, zero16, zero16, zero32, len32, len32, nameLen, zero16, zero16, zero16, zero16, zero32, le32(offset), nameData] {
                central.append(chunk)
            }
        }
        let cdOffset = UInt32(body.count), cdSize = UInt32(central.count), count = UInt16(entries.count)
        var out = body
        out.append(central)
        for chunk in [le32(0x0605_4b50), le16(0), le16(0), le16(count), le16(count), le32(cdSize), le32(cdOffset), le16(0)] {
            out.append(chunk)
        }
        return out
    }

    private func testPBKDF2(_ pass: Data, salt: Data, rounds: UInt32, sha256: Bool) throws -> Data {
        var out = Data(count: 32); let prf = sha256 ? CCPseudoRandomAlgorithm(kCCPRFHmacAlgSHA256) : CCPseudoRandomAlgorithm(kCCPRFHmacAlgSHA1)
        let st: Int32 = out.withUnsafeMutableBytes { o in salt.withUnsafeBytes { s in pass.withUnsafeBytes { p in
            CCKeyDerivationPBKDF(CCPBKDFAlgorithm(kCCPBKDF2), p.bindMemory(to: Int8.self).baseAddress, pass.count, s.bindMemory(to: UInt8.self).baseAddress, salt.count, prf, rounds, o.bindMemory(to: UInt8.self).baseAddress, 32)
        } } }
        XCTAssertEqual(st, Int32(kCCSuccess)); return out
    }
    private func testAESKeyWrap(kek: Data, key: Data) -> Data? {
        var n = key.count + 8, w = Data(count: n)
        let st: Int32 = w.withUnsafeMutableBytes { o in kek.withUnsafeBytes { k in key.withUnsafeBytes { r in
            CCSymmetricKeyWrap(CCWrappingAlgorithm(kCCWRAPAES), CCrfc3394_iv, CCrfc3394_ivLen, k.bindMemory(to: UInt8.self).baseAddress, kek.count, r.bindMemory(to: UInt8.self).baseAddress, key.count, o.bindMemory(to: UInt8.self).baseAddress, &n)
        } } }
        return st == kCCSuccess ? w.prefix(n) : nil
    }
    private func testAESCBCEncrypt(_ plain: Data, key: Data, iv: Data = Data(count: kCCBlockSizeAES128)) throws -> Data {
        var out = Data(count: plain.count + kCCBlockSizeAES128), moved = 0
        let st: CCCryptorStatus = out.withUnsafeMutableBytes { o in plain.withUnsafeBytes { p in key.withUnsafeBytes { k in iv.withUnsafeBytes { i in
            CCCrypt(CCOperation(kCCEncrypt), CCAlgorithm(kCCAlgorithmAES), CCOptions(kCCOptionPKCS7Padding), k.baseAddress, key.count, i.baseAddress, p.baseAddress, plain.count, o.baseAddress, o.count, &moved)
        } } } }
        XCTAssertEqual(st, CCCryptorStatus(kCCSuccess)); out.count = moved; return out
    }
}
#endif
