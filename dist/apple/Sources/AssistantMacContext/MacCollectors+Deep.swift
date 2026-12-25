#if os(macOS)
import AppKit
import Compression
import Foundation
import PDFKit
import TiloLive

/// Deep macOS collectors: Messages, WhatsApp, Notes, Mail, Browsing, Apps/KnowledgeC, and Files/Git.
extension MacContextScraper {
    static func isoString(_ date: Date) -> String { MacIO.iso(date) }

    // MARK: 5. Messages & WhatsApp

    public static func collectMessages(dbPath: String, contactsByHandle: [String: String] = [:], now: Date = Date()) -> [DeviceMessageThreadPayload] {
        SQLiteSnapshot.with(dbPath, default: []) { snap in
            let cutoffApple = MacIO.appleCutoff(now, days: 180), cutoffNano = Int64(cutoffApple * 1_000_000_000)
            let msgCols = snap.tableColumns("message")
            let hasHandle = snap.hasTable("handle") && msgCols.contains("handle_id")
            let assocFilter = SQLiteSnapshot.clause(msgCols, "associated_message_type", "AND COALESCE(m.associated_message_type, 0) = 0")
            let chatSQL = """
                SELECT c.ROWID, COALESCE(c.chat_identifier, ''), COALESCE(c.display_name, ''), COALESCE(c.service_name, ''), CASE WHEN c.style = 43 THEN 1 ELSE 0 END,
                       COUNT(CASE WHEN m.date >= \(cutoffNano) OR (m.date > 0 AND m.date < 100000000000 AND m.date >= \(Int64(cutoffApple))) THEN 1 END), MAX(m.date)
                FROM chat c JOIN chat_message_join cmj ON cmj.chat_id = c.ROWID JOIN message m ON m.ROWID = cmj.message_id
                GROUP BY c.ROWID ORDER BY MAX(m.date) DESC LIMIT 140
                """
            let chats = snap.queryMap(chatSQL) { r -> (id: Int64, ident: String, disp: String, svc: String, grp: Bool, cnt: Int, last: Int64)? in
                let id = r.string(1) ?? "", d = r.string(2) ?? ""
                return (!id.isEmpty || !d.isEmpty) ? (r.int64(0), id, d, r.string(3) ?? "", r.int64(4) != 0, Int(r.int64(5)), r.int64(6)) : nil
            }.sorted { $0.cnt != $1.cnt ? $0.cnt > $1.cnt : $0.last > $1.last }

            return chats.prefix(100).enumerated().compactMap { idx, c in
                var snippets: [String] = []
                let maxS = idx < 40 ? 35 : 20
                let sql = "SELECT m.text, m.attributedBody, m.is_from_me, m.date, \(hasHandle ? "COALESCE(h.id, '')" : "''") FROM message m JOIN chat_message_join cmj ON cmj.message_id = m.ROWID \(hasHandle ? "LEFT JOIN handle h ON h.ROWID = m.handle_id" : "") WHERE cmj.chat_id = \(c.id) \(assocFilter) ORDER BY m.date DESC LIMIT 80"
                snap.query(sql) { r in
                    guard snippets.count < maxS else { return }
                    let txt = r.trimmed(0), raw = !txt.isEmpty ? txt : r.data(1).flatMap(AppleBinaryDecoders.decodeMessagesAttributedBody)
                    guard let raw, let clean = MacContextScrubber.cleanMessageSnippet(raw, maxChars: 360) else { return }
                    let speaker = r.int64(2) != 0 ? "Me: " : (c.grp ? {
                        let h = r.string(4) ?? "", res = resolveContactName(displayName: "", handle: h, lookup: contactsByHandle)
                        let lbl = res.isEmpty ? MacContextScrubber.cleanText(h, maxChars: 30) : res
                        return lbl.isEmpty ? "" : "\(lbl): "
                    }() : "")
                    snippets.append(MacIO.shortDateTag(decodeAppleMessageDate(r.int64(3))) + speaker + clean)
                }
                if snippets.isEmpty && !c.grp && c.ident.count <= 6 && c.ident.allSatisfy(\.isNumber) { return nil }
                return DeviceMessageThreadPayload(
                    contactName: MacContextScrubber.cleanText(resolveContactName(displayName: c.disp, handle: c.ident, lookup: contactsByHandle), maxChars: 80),
                    handle: MacContextScrubber.cleanText(c.ident, maxChars: 80), service: MacContextScrubber.cleanText(c.svc.isEmpty ? "iMessage" : c.svc, maxChars: 30),
                    isGroup: c.grp, messageCount30d: c.cnt, lastMessageIso: decodeAppleMessageDate(c.last).map(MacIO.iso) ?? "", recentSnippets: snippets
                )
            }
        }
    }

    public static func collectWhatsAppMessages(dbPath: String, contactsByHandle: [String: String] = [:], now: Date = Date()) -> [DeviceMessageThreadPayload] {
        SQLiteSnapshot.with(dbPath, default: []) { snap in
            guard snap.hasTable("ZWACHATSESSION"), snap.hasTable("ZWAMESSAGE") else { return [] }
            let sc = snap.tableColumns("ZWACHATSESSION"), mc = snap.tableColumns("ZWAMESSAGE")
            guard sc.isSuperset(of: ["z_pk", "zcontactjid"]), mc.isSuperset(of: ["zchatsession", "ztext", "zmessagedate"]) else { return [] }
            let chatSQL = """
                SELECT s.Z_PK, COALESCE(s.ZCONTACTJID, ''), \(SQLiteSnapshot.col(sc, "zpartnername", "COALESCE(s.ZPARTNERNAME, '')")),
                       \(SQLiteSnapshot.col(sc, "zsessiontype", "COALESCE(s.ZSESSIONTYPE, 0)", fallback: "0")),
                       COUNT(CASE WHEN m.ZMESSAGEDATE >= \(MacIO.appleCutoff(now, days: 180)) THEN 1 END),
                       \(SQLiteSnapshot.col(sc, "zlastmessagedate", "COALESCE(s.ZLASTMESSAGEDATE, 0)", fallback: "MAX(m.ZMESSAGEDATE)")) AS last_dt
                FROM ZWACHATSESSION s JOIN ZWAMESSAGE m ON m.ZCHATSESSION = s.Z_PK
                WHERE COALESCE(s.ZCONTACTJID, '') NOT LIKE '%@status' AND COALESCE(s.ZCONTACTJID, '') NOT LIKE '%@broadcast' AND COALESCE(s.ZCONTACTJID, '') NOT LIKE '%@newsletter'
                GROUP BY s.Z_PK ORDER BY last_dt DESC LIMIT 120
                """
            let chats = snap.queryMap(chatSQL) { r -> (pk: Int64, jid: String, partner: String, grp: Bool, cnt: Int, last: Double)? in
                let j = r.string(1) ?? "", p = r.string(2) ?? ""
                return (!j.isEmpty || !p.isEmpty) ? (r.int64(0), j, p, r.int64(3) == 1 || j.hasSuffix("@g.us"), Int(r.int64(4)), r.double(5)) : nil
            }.sorted { $0.cnt != $1.cnt ? $0.cnt > $1.cnt : $0.last > $1.last }

            let hasGM = snap.hasTable("ZWAGROUPMEMBER") && mc.contains("zgroupmember"), gmc = hasGM ? snap.tableColumns("ZWAGROUPMEMBER") : []
            return chats.prefix(100).enumerated().compactMap { idx, c in
                var snippets: [String] = []
                let maxS = idx < 40 ? 35 : 20
                let sql = "SELECT m.ZTEXT, \(SQLiteSnapshot.col(mc, "zisfromme", "COALESCE(m.ZISFROMME, 0)", fallback: "0")), m.ZMESSAGEDATE, \(SQLiteSnapshot.col(mc, "zpushname", "COALESCE(m.ZPUSHNAME, '')")), \(SQLiteSnapshot.col(mc, "zfromjid", "COALESCE(m.ZFROMJID, '')")), \(SQLiteSnapshot.col(gmc, "zcontactname", "COALESCE(gm.ZCONTACTNAME, '')")), \(SQLiteSnapshot.col(gmc, "zmemberjid", "COALESCE(gm.ZMEMBERJID, '')")) FROM ZWAMESSAGE m \(hasGM ? "LEFT JOIN ZWAGROUPMEMBER gm ON gm.Z_PK = m.ZGROUPMEMBER" : "") WHERE m.ZCHATSESSION = \(c.pk) AND m.ZTEXT IS NOT NULL AND LENGTH(TRIM(m.ZTEXT)) > 0 ORDER BY m.ZMESSAGEDATE DESC LIMIT 80"
                snap.query(sql) { r in
                    guard snippets.count < maxS, let raw = r.string(0), let clean = MacContextScrubber.cleanMessageSnippet(raw, maxChars: 360) else { return }
                    let ts = r.double(2), tag = MacIO.shortDateTag(ts > 0 ? MacIO.appleDate(ts) : nil)
                    let speaker = r.int64(1) != 0 ? "Me: " : (c.grp ? {
                        let gj = r.string(6) ?? "", ph = stripWhatsAppJid(gj.isEmpty ? (r.string(4) ?? "") : gj)
                        let best = [resolveContactName(displayName: "", handle: ph, lookup: contactsByHandle), r.trimmed(5), r.trimmed(3)].first { !$0.isEmpty } ?? ""
                        let lbl = MacContextScrubber.cleanText(best, maxChars: 30)
                        return lbl.isEmpty ? "" : "\(lbl): "
                    }() : "")
                    snippets.append(tag + speaker + clean)
                }
                guard !snippets.isEmpty else { return nil }
                let handle = stripWhatsAppJid(c.jid)
                return DeviceMessageThreadPayload(
                    contactName: MacContextScrubber.cleanText(resolveContactName(displayName: c.partner, handle: handle, lookup: contactsByHandle), maxChars: 80),
                    handle: MacContextScrubber.cleanText(handle, maxChars: 80), service: "WhatsApp", isGroup: c.grp,
                    messageCount30d: c.cnt, lastMessageIso: c.last > 0 ? MacIO.iso(MacIO.appleDate(c.last)) : "", recentSnippets: snippets
                )
            }
        }
    }

    private static func stripWhatsAppJid(_ jid: String) -> String {
        let bare = jid.split(separator: "@").first.map(String.init) ?? jid
        return (!bare.isEmpty && bare.allSatisfy(\.isNumber) && bare.count >= 8) ? "+\(bare)" : bare
    }
    static func mergeMessageThreads(_ t: [DeviceMessageThreadPayload]) -> [DeviceMessageThreadPayload] {
        Array(t.sorted { $0.messageCount30d != $1.messageCount30d ? $0.messageCount30d > $1.messageCount30d : $0.lastMessageIso > $1.lastMessageIso }.prefix(150))
    }
    private static func decodeAppleMessageDate(_ raw: Int64) -> Date? {
        raw > 0 ? MacIO.appleDate(raw > 100_000_000_000 ? Double(raw) / 1_000_000_000.0 : Double(raw)) : nil
    }
    private static func resolveContactName(displayName: String, handle: String, lookup: [String: String]) -> String {
        if !displayName.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty { return displayName }
        if let exact = lookup[handle.lowercased()] { return exact }
        let n = normalizePhone(handle); return (!n.isEmpty ? lookup[n] : nil) ?? ""
    }

    // MARK: 6. Apple Notes

    public static func collectNotes(dbPath: String) -> [DeviceNotePayload] {
        collectNotes(dbPath: dbPath, directScanAt: nil)
    }

    // The backup importer also reads NoteStore. Only the selected, direct
    // Mac collector receives the time of a host-supported explicit scan.
    static func collectNotes(dbPath: String, directScanAt: Date?) -> [DeviceNotePayload] {
        SQLiteSnapshot.with(dbPath, default: []) { snap in
            let sql = """
                SELECT COALESCE(n.ZTITLE1, ''), COALESCE(f.ZTITLE2, ''), COALESCE(n.ZMODIFICATIONDATE1, 0),
                       COALESCE(n.ZSNIPPET, ''), d.ZDATA,
                       n.ZISPASSWORDPROTECTED = 0 AND n.ZMARKEDFORDELETION = 0
                           AND typeof(n.ZMODIFICATIONDATE1) IN ('integer', 'real')
                FROM ZICCLOUDSYNCINGOBJECT n
                LEFT JOIN ZICCLOUDSYNCINGOBJECT f ON f.Z_PK = n.ZFOLDER
                LEFT JOIN ZICNOTEDATA d ON d.Z_PK = n.ZNOTEDATA
                WHERE n.ZTITLE1 IS NOT NULL AND COALESCE(n.ZMARKEDFORDELETION, 0) = 0
                      AND COALESCE(n.ZISPASSWORDPROTECTED, 0) = 0
                ORDER BY n.ZMODIFICATIONDATE1 DESC LIMIT 280
                """
            return Array(snap.queryMap(sql) { r in
                let title = r.clean(0, maxChars: 140); guard !title.isEmpty else { return nil }
                var body = r.data(4).flatMap(AppleBinaryDecoders.decodeAppleNoteBody) ?? r.string(3) ?? ""
                if body.hasPrefix(title) { body = String(body.dropFirst(title.count)) }
                let mod = r.double(2)
                var note = DeviceNotePayload(title: title, folder: r.clean(1, maxChars: 60),
                    modifiedIso: mod > 0 && mod.isFinite ? MacIO.iso(MacIO.appleDate(mod)) : "",
                    excerpt: MacContextScrubber.cleanMessageSnippet(body, maxChars: 1500) ?? "")
                if let directScanAt, r.int64(5) == 1, mod > 0, MacIO.appleDate(mod) <= directScanAt,
                   !note.excerpt.isEmpty {
                    note.origin = .appleNotes
                }
                return note
            }.prefix(250))
        }
    }

    // MARK: 7. Apple Mail

    private static let highValueSubjTokens = [
        "flight", "boarding pass", "itinerary", "booking confirmation", "reservation", "hotel confirmation", "flight change", "gate change", "check-in", "delayed", "flug", "buchungsbestätigung", "bahn", "ticket",
        "invoice", "rechnung", "facture", "factura", "receipt", "quittung", "beleg", "reçu", "recibo",
        "payment", "paid", "bezahlt", "bezahlung", "zahlung", "zahlungseingang", "zahlungsbestätigung", "paiement", "pago",
        "past due", "overdue", "billing", "card charged", "charged", "transaction", "spent", "purchase", "approved", "settled",
        "lastschrift", "abbuchung", "überweisung", "gutschrift", "refund", "wire transfer", "bank transfer", "statement", "kontoauszug",
        "subscription", "renewal", "trial ending", "expiring", "restored", "reactivated", "canceled", "cancelled", "stornierung",
        "order confirmation", "bestellbestätigung", "tax", "finanzamt", "steuer", "contract", "vertrag", "agreement", "docusign", "signature required", "signed", "completed:", "action required", "action needed",
        "visa", "passport", "appointment", "termin", "calendar invitation", "invited you to", "pull request", "review requested",
    ]
    private static let bulkSenderTokens = [
        "noreply", "no-reply", "donotreply", "do-not-reply", "mailer-daemon", "newsletter", "digest@", "marketing@", "promo@", "promotions@", "offers@", "deals@", "sales@", "bounce@", "unsubscribe", "notifications@",
        "updates@", "news@", "campaign@", "events@", "community@", "substack.com", "beehiiv.com", "mailchimp", "klaviyo", "hubspotemail", "mktomail", "list-manage", "linkedin.com", "facebookmail.com", "instagram.com",
        "twitter.com", "redditmail.com", "quora.com", "medium.com", "pinterest.com", "tiktok.com", "meetup.com", "instacart.com", "ubereats.com", "doordash.com", "deliveroo", "wolt.com", "lieferando", "grubhub.com",
        "postmates.com", "spotify.com", "netflix.com", "temu.com", "shein.com", "groupon.com",
    ]
    private static let lowTrustSpamTLDs = [
        ".top", ".click", ".icu", ".buzz", ".cfd", ".sbs", ".gq", ".tk", ".ml", ".ga", ".cf",
    ]
    private static let bulkSubjTokens = [
        "unsubscribe", "weekly digest", "daily digest", "monthly digest", "black friday", "cyber monday", "% off", "sale ends", "flash sale", "limited time", "deal of the day", "special offer", "save up to", "last chance",
        "early access", "winter sale", "summer sale", "holiday sale", "shop now", "claim your", "free shipping", "exclusive offer", "viewed your profile", "new connection", "people you may know", "jobs for you",
        "trending on", "top stories", "new post from", "your order has been delivered", "rate your delivery", "how was your order", "your receipt from instacart", "your uber eats order", "rabatt", "angebot",
    ]

    private static func isBulkOrPromoMail(_ address: String, subject: String, snippet: String = "") -> Bool {
        let addr = address.lowercased(), subj = subject.lowercased(), snip = snippet.lowercased()
        let domain = addr.split(separator: "@", maxSplits: 1).last.map(String.init) ?? addr
        let hasLowTrustTLD = lowTrustSpamTLDs.contains(where: { domain.hasSuffix($0) })
        if !(hasLowTrustTLD || addr.contains("promo") || addr.contains("marketing")) {
            if highValueSubjTokens.contains(where: subj.contains) { return false }
            let closingSnipTokens = [
                "payment received", "payment succeeded", "payment confirmed", "payment processed",
                "thank you for your payment", "invoice paid", "amount paid", "paid in full",
                "receipt for", "card was charged", "transaction approved", "zahlung erhalten", "erfolgreich bezahlt",
            ]
            if !snip.isEmpty && closingSnipTokens.contains(where: snip.contains) { return false }
            let billingSenders = [
                "stripe.com", "paypal.com", "paddle.com", "lemonsqueezy.com", "chargebee.com", "recurly.com",
                "squareup.com", "quickbooks.com", "xero.com",
                "billing@", "receipts@", "invoices@", "payments@", "accounting@", "finance@",
            ]
            if billingSenders.contains(where: addr.contains),
               ["payment", "receipt", "invoice", "bill", "charge", "plan", "renew", "paid", "transaction"].contains(where: subj.contains) { return false }
        }
        return hasLowTrustTLD || bulkSenderTokens.contains(where: addr.contains) || bulkSubjTokens.contains(where: subj.contains)
    }

    public static func collectMail(mailRootPath: String, ownEmails: Set<String> = [], now: Date = Date()) -> [DeviceMailThreadPayload] {
        guard let indexPath = findMailEnvelopeIndex(mailRootPath: mailRootPath) else { return [] }
        var ownNormalized = Set(ownEmails.map { $0.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() }.filter { !$0.isEmpty })
        return SQLiteSnapshot.with(indexPath, default: []) { snap in
            let cutoff = Int64(now.timeIntervalSince1970 - 180 * 86_400), draftCutoff = Int64(now.timeIntervalSince1970 - 60 * 86_400)
            let c = snap.tableColumns("messages")
            let hasSum = snap.hasTable("summaries") && c.contains("summary")
            let hasRec = snap.hasTable("recipients") && snap.tableColumns("recipients").isSuperset(of: ["message", "address"])
            let sumSel = hasSum ? "COALESCE(sm.summary, '')" : "''"
            let baseFrom = "FROM messages m LEFT JOIN addresses a ON a.ROWID = m.sender LEFT JOIN subjects s ON s.ROWID = m.subject LEFT JOIN mailboxes mb ON mb.ROWID = m.mailbox \(hasSum ? "LEFT JOIN summaries sm ON sm.ROWID = m.summary" : "")"
            let dtExpr = c.contains("date_sent") ? "COALESCE(NULLIF(m.date_sent, 0), m.date_received, 0)" : "COALESCE(m.date_received, 0)"
            let archiveDtExpr = c.contains("date_sent") ? "MAX(COALESCE(m.date_received, 0), COALESCE(m.date_sent, 0))" : "COALESCE(m.date_received, 0)"
            let recSel = hasRec ? "COALESCE((SELECT GROUP_CONCAT(COALESCE(NULLIF(ra.comment, ''), ra.address), ', ') FROM recipients r JOIN addresses ra ON ra.ROWID = r.address WHERE r.message = m.ROWID LIMIT 3), ''), COALESCE((SELECT ra.address FROM recipients r JOIN addresses ra ON ra.ROWID = r.address WHERE r.message = m.ROWID LIMIT 1), '')" : "'', ''"

            struct RawMail { var rowId: Int64, sender, addr, subj, mb, snip, direction: String, unix: Int64, role: String }
            var senderCounts: [String: Int] = [:], sentRows: [RawMail] = [], draftRows: [RawMail] = [], humanRows: [RawMail] = [], bulkRows: [RawMail] = []
            let mbName: (String, Int) -> String = { MacContextScrubber.cleanText(URL(string: $0)?.lastPathComponent.removingPercentEncoding ?? $0, maxChars: $1) }

            let draftMarkers = ["draft", "entw", "brouillon", "borrador", "bozz", "concept"]
            let sentMarkers = ["sent", "gesendet", "envoy", "enviado", "inviat", "verzonden"]
            // Zero-setup own-email discovery directly from Apple Mail's Sent mailboxes so outbound replies
            // archived in All Mail / Archive are classified accurately even without Contacts Me-card access.
            let sentCond = "(" + sentMarkers.map { "lower(COALESCE(mb.url, '')) LIKE '%\($0)%'" }.joined(separator: " OR ") + ")"
            snap.query("SELECT DISTINCT lower(trim(COALESCE(a.address, ''))) FROM messages m JOIN addresses a ON a.ROWID = m.sender JOIN mailboxes mb ON mb.ROWID = m.mailbox WHERE COALESCE(m.deleted, 0) = 0 AND \(sentCond) AND a.address LIKE '%@%' LIMIT 32") { r in
                let addr = r.clean(0, maxChars: 90).lowercased()
                if addr.contains("@") && !addr.contains("noreply") && !addr.contains("no-reply") && !addr.contains("mailer-daemon") {
                    ownNormalized.insert(addr)
                }
            }
            for isDraft in [false, true] {
                let markers = isDraft ? draftMarkers : sentMarkers
                let cond = "(" + markers.map { "lower(COALESCE(mb.url, '')) LIKE '%\($0)%'" }.joined(separator: " OR ") + ")"
                snap.query("SELECT m.ROWID, COALESCE(a.comment, ''), COALESCE(a.address, ''), COALESCE(s.subject, ''), COALESCE(mb.url, ''), \(dtExpr) AS dt, \(sumSel), \(recSel) \(baseFrom) WHERE COALESCE(m.deleted, 0) = 0 AND \(dtExpr) >= \(isDraft ? draftCutoff : cutoff) AND \(cond) ORDER BY dt DESC LIMIT \(isDraft ? 20 : 300)") { r in
                    let rawFrom = r.clean(2, maxChars: 90).lowercased()
                    if !isDraft && rawFrom.contains("@") && !rawFrom.contains("noreply") && !rawFrom.contains("no-reply") && !rawFrom.contains("mailer-daemon") {
                        ownNormalized.insert(rawFrom)
                    }
                    guard let subj = MacContextScrubber.cleanMessageSnippet(r.string(3) ?? "", maxChars: 160) else { return }
                    let rl = r.clean(7, maxChars: 80), ra = r.clean(8, maxChars: 90).lowercased()
                    let sender = isDraft ? (rl.isEmpty ? "Draft" : "Draft to: \(rl)") : (rl.isEmpty ? "To: \(ra.isEmpty ? MacContextScrubber.cleanText(r.string(1) ?? "Recipient", maxChars: 70) : ra)" : "To: \(rl)")
                    let addr = isDraft ? ra : (ra.isEmpty ? rawFrom : ra)
                    let mb = isDraft ? "Draft" : { let m = mbName(r.string(4) ?? "", 50); return m.isEmpty ? "Sent" : m }()
                    if !isDraft && !addr.isEmpty { senderCounts[addr, default: 0] += 1 }
                    let row = RawMail(rowId: r.int64(0), sender: sender, addr: addr, subj: subj, mb: mb, snip: MacContextScrubber.cleanMessageSnippet(r.string(6) ?? "", maxChars: 400) ?? "", direction: isDraft ? "draft" : "outbound", unix: r.int64(5), role: isDraft ? "D" : "S")
                    if isDraft { draftRows.append(row) } else { sentRows.append(row) }
                }
            }

            let excl = ["junk", "spam", "trash", "deleted", "papierkorb", "corbeille", "papelera"] + draftMarkers + sentMarkers
            let exclSQL = excl.map { "AND lower(COALESCE(mb.url, '')) NOT LIKE '%\($0)%'" }.joined(separator: " ")
            snap.query("SELECT m.ROWID, COALESCE(a.comment, ''), COALESCE(a.address, ''), COALESCE(s.subject, ''), COALESCE(mb.url, ''), \(archiveDtExpr) AS dt, \(sumSel), \(SQLiteSnapshot.col(c, "read", "COALESCE(m.read, 1)", fallback: "1")), \(SQLiteSnapshot.col(c, "flagged", "COALESCE(m.flagged, 0)", fallback: "0")), \(SQLiteSnapshot.col(c, "flags", "COALESCE(m.flags, 0)", fallback: "0")), \(recSel) \(baseFrom) WHERE COALESCE(m.deleted, 0) = 0 AND \(archiveDtExpr) >= \(cutoff) \(exclSQL) ORDER BY dt DESC LIMIT 4000") { r in
                guard let subj = MacContextScrubber.cleanMessageSnippet(r.string(3) ?? "", maxChars: 160) else { return }
                let baseMB = mbName(r.string(4) ?? "", 34); guard !excl.contains(where: baseMB.lowercased().contains) else { return }
                let flags = [(r.int64(7) == 0, "unread"), (r.int64(8) != 0, "flagged"), ((r.int64(9) & 4) != 0, "replied")].filter(\.0).map(\.1)
                let snip = MacContextScrubber.cleanMessageSnippet(r.string(6) ?? "", maxChars: 400) ?? ""
                let rawSenderAddr = r.clean(2, maxChars: 90).lowercased()
                // Catch outbound messages archived in All Mail / Archive / custom folders where the sender IS the user!
                let isOwnOutbound = !rawSenderAddr.isEmpty && ownNormalized.contains(rawSenderAddr)
                if isOwnOutbound {
                    let rl = r.clean(10, maxChars: 80), ra = r.clean(11, maxChars: 90).lowercased()
                    let targetAddr = ra.isEmpty ? rawSenderAddr : ra
                    let senderLabel = rl.isEmpty ? "To: \(targetAddr)" : "To: \(rl)"
                    if !targetAddr.isEmpty { senderCounts[targetAddr, default: 0] += 1 }
                    sentRows.append(RawMail(rowId: r.int64(0), sender: senderLabel, addr: targetAddr, subj: subj, mb: "\(baseMB) [outbound]", snip: snip, direction: "outbound", unix: r.int64(5), role: "S"))
                    return
                }
                let isBulk = isBulkOrPromoMail(rawSenderAddr, subject: subj, snippet: snip)
                if !rawSenderAddr.isEmpty && !isBulk { senderCounts[rawSenderAddr, default: 0] += 1 }
                let item = RawMail(rowId: r.int64(0), sender: r.clean(1, maxChars: 70), addr: rawSenderAddr, subj: subj, mb: flags.isEmpty ? baseMB : "\(baseMB) [\(flags.joined(separator: ","))]", snip: snip, direction: "inbound", unix: r.int64(5), role: "R")
                if isBulk { if bulkRows.count < 20 { bulkRows.append(item) } } else { humanRows.append(item) }
            }

            func dedupe(_ items: [RawMail], limit: Int) -> [(rowId: Int64, payload: DeviceMailThreadPayload)] {
                var seen: Set<String> = [], res: [(Int64, DeviceMailThreadPayload)] = []
                for it in items.sorted(by: { $0.unix > $1.unix }) where res.count < limit {
                    let norm = ["re: ", "aw: ", "fwd: ", "wg: ", "sv: ", "tr: ", "rv: "].reduce(it.subj.lowercased()) { $0.replacingOccurrences(of: $1, with: "") }.trimmingCharacters(in: .whitespaces)
                    guard seen.insert("\(it.role)|\(it.addr)|\(norm)").inserted else { continue }
                    let p = DeviceMailThreadPayload(sender: it.sender, senderAddress: it.addr, subject: it.subj, mailbox: it.mb, dateIso: it.unix > 0 ? MacIO.iso(Date(timeIntervalSince1970: Double(it.unix))) : "", count30d: senderCounts[it.addr] ?? 1, snippet: it.snip, direction: it.direction, body: "")
                    res.append((it.rowId, p))
                }
                return res
            }
            let drafts = dedupe(draftRows, limit: 20), sent = dedupe(sentRows, limit: 140)
            var inbox = dedupe(humanRows, limit: 240)
            if inbox.count < 10 && !bulkRows.isEmpty { inbox += dedupe(bulkRows, limit: 10 - inbox.count) }
            var combined = drafts, si = 0, ii = 0
            while (si < sent.count || ii < inbox.count) && combined.count < 400 {
                if ii < inbox.count { combined.append(inbox[ii]); ii += 1 }
                if ii < inbox.count && combined.count < 400 { combined.append(inbox[ii]); ii += 1 }
                if si < sent.count && combined.count < 400 { combined.append(sent[si]); si += 1 }
            }
            // Enrich up to 120 highest-signal recent threads with full scrubbed `.emlx` email bodies
            // so contract/signing/security/investor/personal nuance and closure confirmations are preserved.
            let mailVersionDir = URL(fileURLWithPath: indexPath).deletingLastPathComponent().deletingLastPathComponent()
            enrichMailWithEMLXBodies(&combined, searchRoot: mailVersionDir, maxMessages: 120)
            return combined.map(\.payload)
        }
    }

    /// Locates `.emlx` files matching target `Envelope Index` ROWIDs in one fast pass and populates
    /// `payload.body` (and enriches `snippet`) with scrubbed full message bodies (up to 2,400 chars).
    private static func enrichMailWithEMLXBodies(
        _ items: inout [(rowId: Int64, payload: DeviceMailThreadPayload)],
        searchRoot: URL,
        maxMessages: Int
    ) {
        guard !items.isEmpty, maxMessages > 0 else { return }
        let scoredIndices: [(score: Int, idx: Int)] = items.enumerated().map { idx, entry in
            let p = entry.payload
            var s = max(0, 140 - idx)
            let mbLow = p.mailbox.lowercased()
            let subjLow = p.subject.lowercased()
            if p.direction == "draft" || mbLow == "draft" { s += 200 }
            if mbLow.contains("flagged") { s += 160 }
            if mbLow.contains("unread") { s += 110 }
            if p.direction == "outbound" || mbLow.contains("sent") || p.sender.hasPrefix("To:") { s += 90 }
            if highValueSubjTokens.contains(where: subjLow.contains) { s += 100 }
            return (s, idx)
        }.sorted { $0.score > $1.score }

        let targetIndices = Array(scoredIndices.prefix(maxMessages).map(\.idx))
        var targetRowIDs: Set<Int64> = []
        for idx in targetIndices where items[idx].rowId > 0 {
            targetRowIDs.insert(items[idx].rowId)
        }
        guard !targetRowIDs.isEmpty else { return }

        var foundByRowID: [Int64: URL] = [:]
        let fm = FileManager.default
        if let enumerator = fm.enumerator(
            at: searchRoot,
            includingPropertiesForKeys: [.isDirectoryKey, .fileSizeKey],
            options: [.skipsHiddenFiles]
        ) {
            var visited = 0
            while let url = enumerator.nextObject() as? URL {
                visited += 1
                if visited > 250_000 || foundByRowID.count >= targetRowIDs.count { break }
                let name = url.lastPathComponent
                let low = name.lowercased()
                if name == "Attachments" || name == "MailData" || low.contains("trash") || low.contains("junk") || low.contains("spam") || low.contains("deleted") {
                    enumerator.skipDescendants()
                    continue
                }
                guard name.hasSuffix(".emlx") else { continue }
                let stem = name.split(separator: ".", maxSplits: 1).first.map(String.init) ?? ""
                guard let rid = Int64(stem), targetRowIDs.contains(rid) else { continue }
                if foundByRowID[rid] == nil || !name.hasSuffix(".partial.emlx") {
                    foundByRowID[rid] = url
                }
            }
        }

        for idx in targetIndices {
            let rid = items[idx].rowId
            guard let url = foundByRowID[rid],
                  let body = extractEMLXPlainBody(from: url, maxChars: 2_400),
                  !body.isEmpty
            else { continue }
            items[idx].payload.body = body
            // Keep `snippet` compact (<= 240 chars) when full `body` is populated so we never
            // double-encode 120 x 1.2 KB into the Mail JSON section budget and drop older threads.
            if items[idx].payload.snippet.count < 160 && body.count > items[idx].payload.snippet.count + 20 {
                items[idx].payload.snippet = String(body.prefix(240))
            }
        }
    }

    /// Pure-Swift Apple Mail `.emlx` RFC-822 parser: extracts the clean fresh body (prefers `text/plain`,
    /// falls back to tag-stripped `text/html`, decodes quoted-printable/base64, trims quoted reply chains,
    /// and scrubs OTPs/secrets/tokens).
    public static func extractEMLXPlainBody(from url: URL, maxChars: Int = 1_800) -> String? {
        guard let sz = (try? url.resourceValues(forKeys: [.fileSizeKey]).fileSize),
              sz > 32, sz <= 2 * 1024 * 1024,
              let data = try? Data(contentsOf: url, options: .mappedIfSafe)
        else { return nil }

        // Line 1 of Apple `.emlx` is the decimal byte count of the raw RFC-822 message.
        var messageSlice = data
        if let nl = data.firstIndex(of: 0x0A), nl < 24,
           let countStr = String(data: data[..<nl], encoding: .ascii)?.trimmingCharacters(in: .whitespacesAndNewlines),
           let byteCount = Int(countStr), byteCount > 16
        {
            let start = nl + 1
            let end = min(data.count, start + byteCount)
            if start < end { messageSlice = data[start..<end] }
        }
        guard let rawText = String(data: messageSlice, encoding: .utf8) ?? String(data: messageSlice, encoding: .isoLatin1) else {
            return nil
        }

        let extracted = extractMIMETextBody(rawText)
        guard !extracted.isEmpty else { return nil }
        let fresh = trimQuotedEmailReply(extracted)
        let cleaned = MacContextScrubber.cleanMessageSnippet(fresh.isEmpty ? extracted : fresh, maxChars: maxChars)
        return cleaned?.isEmpty == false ? cleaned : nil
    }

    private static func extractMIMETextBody(_ raw: String) -> String {
        let norm = raw.replacingOccurrences(of: "\r\n", with: "\n")
        guard let split = norm.range(of: "\n\n") else { return "" }
        let headerBlock = String(norm[..<split.lowerBound])
        let body = String(norm[split.upperBound...])
        let unfoldedHeaders = headerBlock.replacingOccurrences(of: "\n[ \t]+", with: " ", options: .regularExpression)

        var contentType = "text/plain"
        var transferEncoding = ""
        for line in unfoldedHeaders.split(separator: "\n") {
            let low = line.lowercased()
            if low.hasPrefix("content-type:") {
                contentType = String(line.dropFirst("content-type:".count)).trimmingCharacters(in: .whitespaces)
            } else if low.hasPrefix("content-transfer-encoding:") {
                transferEncoding = String(line.dropFirst("content-transfer-encoding:".count)).trimmingCharacters(in: .whitespaces).lowercased()
            }
        }

        let ctLow = contentType.lowercased()
        if ctLow.contains("multipart/"), let boundary = parseMIMEBoundary(from: contentType) {
            let delimiter = "--\(boundary)"
            let parts = body.components(separatedBy: delimiter).dropFirst()
            var plainParts: [String] = []
            var htmlParts: [String] = []
            for part in parts.prefix(12) {
                let trimmed = part.trimmingCharacters(in: .whitespacesAndNewlines)
                if trimmed.isEmpty || trimmed.hasPrefix("--") { continue }
                let partStr = part.hasPrefix("\n") ? String(part.dropFirst()) : part
                guard let pSplit = partStr.range(of: "\n\n") else { continue }
                let pHdr = String(partStr[..<pSplit.lowerBound]).replacingOccurrences(of: "\n[ \t]+", with: " ", options: .regularExpression).lowercased()
                if pHdr.contains("content-disposition: attachment") { continue }
                if pHdr.contains("multipart/") {
                    let nested = extractMIMETextBody(partStr)
                    if !nested.isEmpty { plainParts.append(nested) }
                    continue
                }
                let pBody = String(partStr[pSplit.upperBound...])
                let enc = pHdr.contains("quoted-printable") ? "quoted-printable" : (pHdr.contains("base64") ? "base64" : "")
                let decoded = decodeMIMEBody(pBody, encoding: enc)
                if pHdr.contains("text/plain") || !pHdr.contains("content-type:") {
                    if !decoded.isEmpty { plainParts.append(decoded) }
                } else if pHdr.contains("text/html") {
                    let stripped = stripHTMLToText(decoded)
                    if !stripped.isEmpty { htmlParts.append(stripped) }
                }
            }
            if !plainParts.isEmpty { return plainParts.joined(separator: "\n") }
            if !htmlParts.isEmpty { return htmlParts.joined(separator: "\n") }
            return ""
        }

        let decoded = decodeMIMEBody(body, encoding: transferEncoding)
        return ctLow.contains("text/html") ? stripHTMLToText(decoded) : decoded
    }

    private static func parseMIMEBoundary(from contentType: String) -> String? {
        guard let range = contentType.range(of: "boundary=", options: .caseInsensitive) else { return nil }
        var rest = String(contentType[range.upperBound...]).trimmingCharacters(in: .whitespaces)
        if rest.hasPrefix("\"") {
            rest = String(rest.dropFirst())
            if let endQuote = rest.firstIndex(of: "\"") { return String(rest[..<endQuote]) }
        }
        if let semi = rest.firstIndex(of: ";") { rest = String(rest[..<semi]) }
        let clean = rest.trimmingCharacters(in: .whitespacesAndNewlines)
        return clean.isEmpty ? nil : clean
    }

    private static func decodeMIMEBody(_ body: String, encoding: String) -> String {
        if encoding.contains("base64") {
            let compact = body.filter { !$0.isWhitespace && !$0.isNewline }
            if let data = Data(base64Encoded: compact, options: .ignoreUnknownCharacters),
               let str = String(data: data, encoding: .utf8) ?? String(data: data, encoding: .isoLatin1)
            {
                return str
            }
            return ""
        }
        if encoding.contains("quoted-printable") {
            return decodeQuotedPrintable(body)
        }
        return body
    }

    private static func decodeQuotedPrintable(_ raw: String) -> String {
        let softUnwrapped = raw.replacingOccurrences(of: "=\n", with: "")
        var bytes: [UInt8] = []
        bytes.reserveCapacity(min(softUnwrapped.utf8.count, 32_768))
        let utf8 = Array(softUnwrapped.utf8)
        var i = 0
        while i < utf8.count && bytes.count < 32_768 {
            if utf8[i] == 0x3D, i + 2 < utf8.count,
               let hi = hexNibble(utf8[i + 1]), let lo = hexNibble(utf8[i + 2])
            {
                bytes.append((hi << 4) | lo)
                i += 3
            } else {
                bytes.append(utf8[i])
                i += 1
            }
        }
        return String(decoding: bytes, as: UTF8.self)
    }

    private static func hexNibble(_ b: UInt8) -> UInt8? {
        switch b {
        case 48...57: b - 48
        case 65...70: b - 55
        case 97...102: b - 87
        default: nil
        }
    }

    private static func stripHTMLToText(_ html: String) -> String {
        var s = html
        for tag in ["style", "script", "head"] {
            s = s.replacingOccurrences(of: "<\(tag)\\b[^>]*>[\\s\\S]*?</\(tag)>", with: " ", options: [.regularExpression, .caseInsensitive])
        }
        s = s.replacingOccurrences(of: "<(br|p|div|tr|li|h[1-6])\\b[^>]*>", with: "\n", options: [.regularExpression, .caseInsensitive])
        s = stripXMLTags(s)
        return s.replacingOccurrences(of: "&nbsp;", with: " ")
    }

    private static func trimQuotedEmailReply(_ text: String) -> String {
        var kept: [String] = []
        for rawLine in text.split(separator: "\n", omittingEmptySubsequences: false) {
            let trimmed = rawLine.trimmingCharacters(in: .whitespaces)
            let low = trimmed.lowercased()
            if trimmed.hasPrefix(">") { continue }
            if low.hasPrefix("-----original message-----") || low.hasPrefix("---------- forwarded message")
                || (low.hasPrefix("on ") && low.hasSuffix("wrote:"))
                || (low.hasPrefix("am ") && low.hasSuffix("schrieb:"))
                || (low.hasPrefix("from:") && kept.count >= 3)
            {
                break
            }
            kept.append(String(rawLine))
            if kept.count >= 60 { break }
        }
        return kept.joined(separator: "\n").trimmingCharacters(in: .whitespacesAndNewlines)
    }

    static func findMailEnvelopeIndex(mailRootPath: String) -> String? {
        let fm = FileManager.default, root = URL(fileURLWithPath: mailRootPath)
        let direct = root.appendingPathComponent("Envelope Index").path
        if fm.isReadableFile(atPath: direct) { return direct }
        return ((try? fm.contentsOfDirectory(atPath: mailRootPath)) ?? []).filter { $0.hasPrefix("V") }
            .sorted { (Int($0.dropFirst()) ?? 0) > (Int($1.dropFirst()) ?? 0) }
            .map { root.appendingPathComponent("\($0)/MailData/Envelope Index").path }.first { fm.isReadableFile(atPath: $0) }
    }

    // MARK: 8. Browsing

    public static func collectBrowsing(homeDirectory: URL, now: Date = Date()) -> DeviceBrowsingPayload {
        var domainCounts: [String: (count: Int, browser: String)] = [:], recentPages: [DeviceWebPagePayload] = [], bookmarks: [DeviceBookmarkPayload] = []
        collectSafariHistory(dbPath: homeDirectory.appendingPathComponent("Library/Safari/History.db").path, browser: "Safari", now: now, domainCounts: &domainCounts, recentPages: &recentPages)
        collectSafariBookmarks(plistPath: homeDirectory.appendingPathComponent("Library/Safari/Bookmarks.plist").path, browser: "Safari", out: &bookmarks)

        let fm = FileManager.default
        for (name, rel) in [("Chrome", "Library/Application Support/Google/Chrome"), ("Arc", "Library/Application Support/Arc/User Data"), ("Brave", "Library/Application Support/BraveSoftware/Brave-Browser"), ("Edge", "Library/Application Support/Microsoft Edge"), ("Dia", "Library/Application Support/Dia/User Data")] {
            let rootDir = homeDirectory.appendingPathComponent(rel)
            let matched = ((try? fm.contentsOfDirectory(atPath: rootDir.path)) ?? []).filter { $0 == "Default" || $0.hasPrefix("Profile ") }.sorted().prefix(5)
            for base in (matched.isEmpty ? [rootDir.appendingPathComponent("Default")] : matched.map { rootDir.appendingPathComponent($0) }) {
                collectChromiumHistory(dbPath: base.appendingPathComponent("History").path, browser: name, now: now, domainCounts: &domainCounts, recentPages: &recentPages)
                collectChromiumBookmarks(jsonPath: base.appendingPathComponent("Bookmarks").path, browser: name, out: &bookmarks)
            }
        }
        collectFirefoxBrowsing(homeDirectory: homeDirectory, now: now, domainCounts: &domainCounts, recentPages: &recentPages, bookmarks: &bookmarks)

        var out = DeviceBrowsingPayload(), seenP = Set<String>(), seenB = Set<String>()
        out.topDomains = domainCounts.sorted { $0.value.count > $1.value.count }.prefix(120).map { DeviceDomainVisitPayload(domain: $0.key, visitCount: $0.value.count, browser: $0.value.browser) }
        out.recentPages = Array(recentPages.sorted { $0.visitedIso > $1.visitedIso }.filter { seenP.insert("\($0.domain)|\($0.title.lowercased())").inserted }.prefix(250))
        out.bookmarks = Array(bookmarks.filter { seenB.insert("\($0.domain)|\($0.title.lowercased())").inserted }.prefix(150))
        return out
    }

    private static func recordVisit(_ rawURL: String?, title: String, visits: Int, browser: String, iso: String, titleCap: Int = 120, pageCap: Int = 400, domainCounts: inout [String: (count: Int, browser: String)], recentPages: inout [DeviceWebPagePayload]) {
        guard let rawURL, let safe = MacContextScrubber.sanitizeURL(rawURL) else { return }
        let ex = domainCounts[safe.domain]
        domainCounts[safe.domain] = ((ex?.count ?? 0) + max(1, visits), ex?.browser ?? browser)
        let t = MacContextScrubber.cleanText(title, maxChars: titleCap)
        if !t.isEmpty && recentPages.count < pageCap { recentPages.append(DeviceWebPagePayload(title: t, domain: safe.domain, path: safe.path, visitedIso: iso, browser: browser)) }
    }

    static func collectSafariHistory(dbPath: String, browser: String, now: Date, limit: Int = 2000, titleCap: Int = 120, pageCap: Int = 300, domainCounts: inout [String: (count: Int, browser: String)], recentPages: inout [DeviceWebPagePayload]) {
        SQLiteSnapshot.with(dbPath) { snap in
            snap.query("SELECT hi.url, COALESCE(hv.title, ''), hv.visit_time FROM history_visits hv JOIN history_items hi ON hi.id = hv.history_item WHERE hv.visit_time >= \(MacIO.appleCutoff(now, days: 60)) ORDER BY hv.visit_time DESC LIMIT \(limit)") { r in
                recordVisit(r.string(0), title: r.string(1) ?? "", visits: 1, browser: browser, iso: MacIO.iso(MacIO.appleDate(r.double(2))), titleCap: titleCap, pageCap: pageCap, domainCounts: &domainCounts, recentPages: &recentPages)
            }
        }
    }

    static func collectSafariBookmarks(plistPath: String, browser: String, cap: Int = 200, out: inout [DeviceBookmarkPayload]) {
        guard let plist = MacIO.readPlist(URL(fileURLWithPath: plistPath)) else { return }
        func walk(_ node: [String: Any], folder: String) {
            guard out.count < cap else { return }
            if let u = node["URLString"] as? String, let safe = MacContextScrubber.sanitizeURL(u) {
                let t = MacContextScrubber.cleanText(((node["URIDictionary"] as? [String: Any])?["title"] as? String) ?? safe.domain, maxChars: 90)
                out.append(DeviceBookmarkPayload(title: t, domain: safe.domain, folder: MacContextScrubber.cleanText(folder, maxChars: 50), browser: browser)); return
            }
            let raw = (node["Title"] as? String) ?? folder
            let next = raw == "com.apple.ReadingList" ? "Reading List" : ((["BookmarksBar", "BookmarksMenu", ""].contains(raw)) ? folder : raw)
            for child in (node["Children"] as? [[String: Any]]) ?? [] { walk(child, folder: next) }
        }
        walk(plist, folder: "")
    }

    private static func collectChromiumHistory(dbPath: String, browser: String, now: Date, domainCounts: inout [String: (count: Int, browser: String)], recentPages: inout [DeviceWebPagePayload]) {
        SQLiteSnapshot.with(dbPath) { snap in
            let cutoff = Int64(((now.timeIntervalSince1970 - 60 * 86_400) + MacIO.chromeEpoch) * 1_000_000)
            snap.query("SELECT url, COALESCE(title, ''), visit_count, last_visit_time FROM urls WHERE last_visit_time >= \(cutoff) ORDER BY last_visit_time DESC LIMIT 1500") { r in
                let unix = (Double(r.int64(3)) / 1_000_000.0) - MacIO.chromeEpoch
                recordVisit(r.string(0), title: r.string(1) ?? "", visits: Int(r.int64(2)), browser: browser, iso: unix > 0 ? MacIO.iso(Date(timeIntervalSince1970: unix)) : "", domainCounts: &domainCounts, recentPages: &recentPages)
            }
        }
    }

    private static func collectChromiumBookmarks(jsonPath: String, browser: String, out: inout [DeviceBookmarkPayload]) {
        guard let roots = MacIO.readJSON(URL(fileURLWithPath: jsonPath))?["roots"] as? [String: Any] else { return }
        func walk(_ node: [String: Any], folder: String) {
            guard out.count < 200 else { return }
            if (node["type"] as? String) == "url", let u = node["url"] as? String, let safe = MacContextScrubber.sanitizeURL(u) {
                out.append(DeviceBookmarkPayload(title: MacContextScrubber.cleanText((node["name"] as? String) ?? safe.domain, maxChars: 90), domain: safe.domain, folder: MacContextScrubber.cleanText(folder, maxChars: 50), browser: browser)); return
            }
            for child in (node["children"] as? [[String: Any]]) ?? [] { walk(child, folder: (node["name"] as? String) ?? folder) }
        }
        for case let d as [String: Any] in roots.values { walk(d, folder: "") }
    }

    private static func collectFirefoxBrowsing(homeDirectory: URL, now: Date, domainCounts: inout [String: (count: Int, browser: String)], recentPages: inout [DeviceWebPagePayload], bookmarks: inout [DeviceBookmarkPayload]) {
        let root = homeDirectory.appendingPathComponent("Library/Application Support/Firefox/Profiles", isDirectory: true)
        guard let profiles = try? FileManager.default.contentsOfDirectory(at: root, includingPropertiesForKeys: [.isDirectoryKey], options: [.skipsHiddenFiles]) else { return }
        let cutoff = Int64((now.timeIntervalSince1970 - 60 * 86_400) * 1_000_000)
        for p in profiles.prefix(5) {
            SQLiteSnapshot.with(p.appendingPathComponent("places.sqlite").path) { snap in
                guard snap.hasTable("moz_places") else { return }
                snap.query("SELECT p.url, COALESCE(p.title, ''), COALESCE(p.visit_count, 1), COALESCE(p.last_visit_date, 0) FROM moz_places p WHERE p.last_visit_date >= \(cutoff) AND p.url LIKE 'http%' ORDER BY p.last_visit_date DESC LIMIT 1500") { r in
                    let us = Double(r.int64(3))
                    recordVisit(r.string(0), title: r.string(1) ?? "", visits: Int(r.int64(2)), browser: "Firefox", iso: us > 0 ? MacIO.iso(Date(timeIntervalSince1970: us / 1_000_000.0)) : "", domainCounts: &domainCounts, recentPages: &recentPages)
                }
                if snap.hasTable("moz_bookmarks") {
                    snap.query("SELECT p.url, COALESCE(NULLIF(b.title, ''), p.title, '') FROM moz_bookmarks b JOIN moz_places p ON p.id = b.fk WHERE b.type = 1 AND p.url LIKE 'http%' LIMIT 200") { r in
                        guard bookmarks.count < 300, let raw = r.string(0), let safe = MacContextScrubber.sanitizeURL(raw) else { return }
                        let t = MacContextScrubber.cleanText(r.string(1) ?? safe.domain, maxChars: 90)
                        bookmarks.append(DeviceBookmarkPayload(title: t.isEmpty ? safe.domain : t, domain: safe.domain, folder: "Bookmarks", browser: "Firefox"))
                    }
                }
            }
        }
    }

    // MARK: 9. Apps & KnowledgeC

    private static let appCategoryRules: [(String, [String])] = [
        ("Engineering", ["xcode", "vscode", "cursor", "zed", "jetbrains", "terminal", "iterm", "ghostty", "warp", "docker", "developer-tools", "github", "codex", "t3code", "t3-code", "antigravity"]),
        ("Design", ["figma", "sketch", "photoshop", "illustrator", "blender", "graphics-design"]),
        ("Communication", ["slack", "discord", "zoom", "teams", "whatsapp", "telegram", "signal", "mail", "messages", "superhuman", "spark"]),
        ("AI", ["claude", "chatgpt", "ollama", "lmstudio", "perplexity", "wispr", "superwhisper", "macwhisper", "granola"]),
        ("Productivity", ["notion", "obsidian", "linear", "things", "todoist", "bear", "notes", "calendar", "productivity", "excel", "numbers", "keynote", "powerpoint"]),
        ("Browser", ["safari", "chrome", "arc", "firefox", "brave", "dia", "edge", "orion", "zen"]),
        ("Media", ["spotify", "music", "podcasts", "finalcut", "logic", "vlc"]),
    ]

    public struct ScreenTimeHealth: Sendable, Equatable {
        public let trimmedIdleSpanCount: Int
        public let trimmedIdleHours: Double
        public let topIdleApp: String
        public let topIdleAppHours: Double
        public let appearsCaffeinated: Bool
        public let appSwitchHours30d: [Int] // 24 local clock hours counting genuine window-switch starts
    }

    /// Clips an interval `[s, e]` against a sorted list of allowed intervals (e.g., display backlit),
    /// then subtracts a sorted list of excluded intervals (e.g., device locked).
    private static func clipInterval(
        _ s: Double,
        _ e: Double,
        allowed: [(Double, Double)],
        excluded: [(Double, Double)]
    ) -> [(Double, Double)] {
        var cur: [(Double, Double)] = []
        if allowed.isEmpty {
            cur = [(s, e)]
        } else {
            for (as0, ae0) in allowed {
                if ae0 <= s { continue }
                if as0 >= e { break }
                let lo = max(s, as0), hi = min(e, ae0)
                if hi > lo { cur.append((lo, hi)) }
            }
        }
        guard !excluded.isEmpty, !cur.isEmpty else { return cur }
        var out: [(Double, Double)] = []
        for (cs, ce) in cur {
            var segStart = cs
            for (xs, xe) in excluded {
                if xe <= segStart { continue }
                if xs >= ce { break }
                if xs > segStart { out.append((segStart, min(xs, ce))) }
                segStart = max(segStart, xe)
                if segStart >= ce { break }
            }
            if segStart < ce { out.append((segStart, ce)) }
        }
        return out
    }

    private static func loadKnowledgeIntervals(
        _ snap: SQLiteSnapshot,
        cutoff: Double
    ) -> (backlit: [(Double, Double)], locked: [(Double, Double)], hasBacklitOff: Bool) {
        let cols = snap.tableColumns("ZOBJECT")
        guard cols.contains("zvalueinteger") else { return ([], [], false) }
        var backlit: [(Double, Double)] = []
        var locked: [(Double, Double)] = []
        var sawBacklitOff = false
        snap.query("SELECT ZSTREAMNAME, ZVALUEINTEGER, ZSTARTDATE, ZENDDATE FROM ZOBJECT WHERE ZSTREAMNAME IN ('/display/isBacklit', '/device/isLocked') AND ZENDDATE >= \(cutoff) AND ZENDDATE > ZSTARTDATE ORDER BY ZSTARTDATE ASC") { r in
            let stream = r.trimmed(0), val = r.int64(1), s = r.double(2), e = r.double(3)
            if stream == "/display/isBacklit" {
                if val == 1 { backlit.append((s, e)) } else if val == 0 { sawBacklitOff = true }
            } else if stream == "/device/isLocked", val == 1 {
                locked.append((s, e))
            }
        }
        // Only apply backlit clipping if we actually have backlit-ON rows AND some screen-off periods.
        return (sawBacklitOff ? backlit : [], locked, sawBacklitOff)
    }

    private static func idleTrimRule(for category: String, dur: Double) -> (credited: Double, trimmed: Double) {
        // Long continuous single-app focus with zero window switches (e.g., on caffeinated / always-awake Macs
        // when ANY frontmost app — browser, IDE/coding editor, game launcher, chat — sits unattended for hours):
        // trim uniformly so no single unattended app can inflate Screen Time or corrupt awake hours.
        let activeWorkOrMedia = (category == "Engineering" || category == "Design" || category == "AI" || category == "Media")
        let threshold: Double = 90 * 60
        let tailCredit: Double = activeWorkOrMedia ? 30 * 60 : 20 * 60
        if dur > threshold {
            return (tailCredit, dur - tailCredit)
        }
        return (dur, 0)
    }

    private static func addIntervalToHistogram(_ hist: inout [Int], startApple: Double, durationSec: Double, cal: Calendar) {
        guard durationSec >= 5 else { return }
        var cursor = MacIO.appleDate(startApple)
        let endDate = cursor.addingTimeInterval(durationSec)
        var guardSteps = 0
        while cursor < endDate && guardSteps < 24 {
            guardSteps += 1
            let hr = cal.component(.hour, from: cursor)
            let nextHour = cal.nextDate(after: cursor, matching: DateComponents(minute: 0, second: 0), matchingPolicy: .nextTime) ?? endDate
            let segEnd = min(endDate, nextHour)
            let segMins = Int((segEnd.timeIntervalSince(cursor) / 60.0).rounded())
            if (0..<24).contains(hr), segMins > 0 { hist[hr] += segMins }
            if segEnd <= cursor { break }
            cursor = segEnd
        }
    }

    public static func collectApps(applicationDirectories: [URL], knowledgeDBPath: String?, now: Date = Date()) -> DeviceAppsPayload {
        var byBundle: [String: DeviceAppUsagePayload] = [:]
        for dir in applicationDirectories {
            for item in ((try? FileManager.default.contentsOfDirectory(at: dir, includingPropertiesForKeys: nil, options: [.skipsHiddenFiles])) ?? []) where item.pathExtension == "app" {
                let d = MacIO.readPlist(item.appendingPathComponent("Contents/Info.plist"))
                let bid = (d?["CFBundleIdentifier"] as? String) ?? ""
                let name = MacContextScrubber.cleanText((d?["CFBundleDisplayName"] as? String) ?? (d?["CFBundleName"] as? String) ?? item.deletingPathExtension().lastPathComponent, maxChars: 60)
                guard !name.isEmpty else { continue }
                byBundle[(bid.isEmpty ? name : bid).lowercased()] = DeviceAppUsagePayload(name: name, bundleId: MacContextScrubber.cleanText(bid, maxChars: 80), category: classifyApp(name, bid, d?["LSApplicationCategoryType"] as? String), minutes30d: 0, installed: true)
            }
        }
        var hist = [Int](repeating: 0, count: 24), hasK = false
        if let dbPath = knowledgeDBPath {
            SQLiteSnapshot.with(dbPath) { snap in
                let cal = Calendar.current
                let cutoff = MacIO.appleCutoff(now, days: 30)
                let (backlit, locked, _) = loadKnowledgeIntervals(snap, cutoff: cutoff)
                snap.query("SELECT COALESCE(ZVALUESTRING, ''), ZSTARTDATE, ZENDDATE FROM ZOBJECT WHERE ZSTREAMNAME = '/app/usage' AND ZSTARTDATE >= \(cutoff) AND ZENDDATE > ZSTARTDATE") { r in
                    let bid = r.string(0) ?? "", rawStart = r.double(1), rawEnd = r.double(2)
                    guard !bid.isEmpty, rawEnd - rawStart >= 5 else { return }
                    let key = bid.lowercased()
                    let cat = byBundle[key]?.category ?? classifyApp(bid.split(separator: ".").last.map(String.init) ?? bid, bid, nil)
                    let clipped = clipInterval(rawStart, min(rawEnd, rawStart + 14 * 3600), allowed: backlit, excluded: locked)
                    var totalCreditedSec: Double = 0
                    for (cs, ce) in clipped {
                        let rawDur = ce - cs
                        guard rawDur >= 5 else { continue }
                        let (credited, _) = idleTrimRule(for: cat, dur: rawDur)
                        totalCreditedSec += credited
                        addIntervalToHistogram(&hist, startApple: cs, durationSec: credited, cal: cal)
                    }
                    guard totalCreditedSec >= 5 else { return }
                    hasK = true
                    let mins = Int((totalCreditedSec / 60.0).rounded())
                    if var ex = byBundle[key] { ex.minutes30d += mins; byBundle[key] = ex }
                    else {
                        let friendly = bid.split(separator: ".").last.map(String.init) ?? bid
                        byBundle[key] = DeviceAppUsagePayload(name: MacContextScrubber.cleanText(friendly, maxChars: 60), bundleId: MacContextScrubber.cleanText(bid, maxChars: 80), category: cat, minutes30d: mins, installed: false)
                    }
                }
            }
        }
        let capped = Array(byBundle.values.sorted { $0.minutes30d != $1.minutes30d ? $0.minutes30d > $1.minutes30d : $0.name.localizedCaseInsensitiveCompare($1.name) == .orderedAscending }.prefix(120))
        var out = DeviceAppsPayload(); out.apps = capped; out.activeHoursHistogram = hasK ? hist : []; out.categories = Array(Set(capped.map(\.category))).sorted()
        return out
    }

    /// Inspects `knowledgeC.db` for caffeinated / always-awake idle focus contamination (e.g. Safari left focused
    /// overnight for 8-10h) and extracts genuine human window-switch timestamps per hour of day.
    public static func inspectScreenTimeHealth(knowledgeDBPath: String?, now: Date = Date()) -> ScreenTimeHealth {
        guard let dbPath = knowledgeDBPath else {
            return ScreenTimeHealth(trimmedIdleSpanCount: 0, trimmedIdleHours: 0, topIdleApp: "", topIdleAppHours: 0, appearsCaffeinated: false, appSwitchHours30d: [])
        }
        return SQLiteSnapshot.with(dbPath, default: ScreenTimeHealth(trimmedIdleSpanCount: 0, trimmedIdleHours: 0, topIdleApp: "", topIdleAppHours: 0, appearsCaffeinated: false, appSwitchHours30d: [])) { snap in
            let cal = Calendar.current
            let cutoff = MacIO.appleCutoff(now, days: 30)
            let (backlit, locked, hasBacklitOff) = loadKnowledgeIntervals(snap, cutoff: cutoff)
            var idleCount = 0
            var trimmedSecTotal: Double = 0
            var trimmedByApp: [String: Double] = [:]
            var switchHours = [Int](repeating: 0, count: 24)
            var hasAny = false

            snap.query("SELECT COALESCE(ZVALUESTRING, ''), ZSTARTDATE, ZENDDATE FROM ZOBJECT WHERE ZSTREAMNAME = '/app/usage' AND ZSTARTDATE >= \(cutoff) AND ZENDDATE > ZSTARTDATE") { r in
                let bid = r.string(0) ?? "", rawStart = r.double(1), rawEnd = r.double(2)
                guard !bid.isEmpty, rawEnd - rawStart >= 5 else { return }
                hasAny = true
                let friendly = bid.split(separator: ".").last.map(String.init) ?? bid
                let cat = classifyApp(friendly, bid, nil)
                let startHr = cal.component(.hour, from: MacIO.appleDate(rawStart))
                if (0..<24).contains(startHr) { switchHours[startHr] += 1 }

                let clipped = clipInterval(rawStart, min(rawEnd, rawStart + 14 * 3600), allowed: backlit, excluded: locked)
                for (cs, ce) in clipped {
                    let (_, trimmed) = idleTrimRule(for: cat, dur: ce - cs)
                    if trimmed > 0 {
                        idleCount += 1
                        trimmedSecTotal += trimmed
                        trimmedByApp[friendly, default: 0] += trimmed
                    }
                }
            }
            let topIdle = trimmedByApp.max { $0.value < $1.value }
            let trimmedHrs = (trimmedSecTotal / 3600.0 * 10).rounded() / 10
            let topHrs = ((topIdle?.value ?? 0) / 3600.0 * 10).rounded() / 10
            let caffeinated = idleCount >= 3 || (!hasBacklitOff && trimmedHrs >= 4.0)
            return ScreenTimeHealth(
                trimmedIdleSpanCount: idleCount,
                trimmedIdleHours: trimmedHrs,
                topIdleApp: topIdle?.key ?? "",
                topIdleAppHours: topHrs,
                appearsCaffeinated: caffeinated,
                appSwitchHours30d: hasAny ? switchHours : []
            )
        }
    }

    private static func classifyApp(_ name: String, _ bid: String, _ lsCat: String?) -> String {
        let low = "\(name) \(bid) \(lsCat ?? "")".lowercased()
        return appCategoryRules.first { $0.1.contains(where: low.contains) }?.0 ?? "Other"
    }

    // MARK: 10. Recent Files & Git Projects

    public static func collectFiles(homeDirectory: URL) -> [DeviceFileProjectPayload] {
        let fm = FileManager.default, projects = MacProjectScanner.scanProjects(homeDirectory: homeDirectory)
        var documents: [(date: Date, item: DeviceFileProjectPayload)] = []
        let skipPrefixes = [
            "screenshot", "screen shot", "cleanshot", "screen recording",
            "bildschirmfoto", "bildschirmaufnahme",
            "capture d'écran", "capture d’écran", "captura de pantalla",
            "istantanea", "schermata", "schermafbeelding",
        ]
        let skipMarkers = ["password", "secret", "private", "token", "credential", "id_rsa", "id_ed25519", "keychain"]
        let skipExts: Set<String> = ["dmg", "pkg", "zip", "tar", "gz", "bz2", "xz", "7z", "rar", "iso", "env", "pem", "key", "p12", "pfx", "kdbx", "crt", "cer", "png", "jpg", "jpeg", "heic", "heif", "webp", "gif", "svg", "ico", "bmp", "tiff", "tif", "raw", "psd", "mov", "mp4", "m4v", "avi", "mkv", "webm", "mp3", "m4a", "wav", "flac", "aac", "icns", "ttf", "otf", "woff", "woff2", "app", "bin", "o", "a", "dylib"]
        let skipSubdirs: Set<String> = ["node_modules", "target", ".git", "build", "dist", "venv", ".venv", "__pycache__"]

        var roots: [(String, URL, Int)] = [
            ("Desktop", homeDirectory.appendingPathComponent("Desktop", isDirectory: true), 2),
            ("Documents", homeDirectory.appendingPathComponent("Documents", isDirectory: true), 3),
            ("Downloads", homeDirectory.appendingPathComponent("Downloads", isDirectory: true), 1),
        ]
        let iCloud = homeDirectory.appendingPathComponent("Library/Mobile Documents/com~apple~CloudDocs", isDirectory: true)
        if fm.fileExists(atPath: iCloud.path) { roots.append(("iCloud Drive", iCloud, 2)) }
        for p in ((try? fm.contentsOfDirectory(at: homeDirectory.appendingPathComponent("Library/CloudStorage", isDirectory: true), includingPropertiesForKeys: [.isDirectoryKey], options: [.skipsHiddenFiles])) ?? []).prefix(6) where (try? p.resourceValues(forKeys: [.isDirectoryKey]).isDirectory) == true {
            roots.append(("Cloud/\(p.lastPathComponent)", p, 2))
        }

        let keys: [URLResourceKey] = [.isDirectoryKey, .contentModificationDateKey, .fileSizeKey, .ubiquitousItemDownloadingStatusKey]
        func scan(_ dir: URL, label: String, depth: Int, maxDepth: Int) {
            for child in ((try? fm.contentsOfDirectory(at: dir, includingPropertiesForKeys: keys, options: [.skipsHiddenFiles])) ?? []).prefix(depth == 1 ? 250 : 60) {
                let name = child.lastPathComponent, low = name.lowercased(), ext = child.pathExtension.lowercased()
                guard low != ".ds_store", low != ".localized", !skipExts.contains(ext), !skipPrefixes.contains(where: low.hasPrefix), !skipMarkers.contains(where: low.contains) else { continue }
                let vals = try? child.resourceValues(forKeys: Set(keys))
                if vals?.ubiquitousItemDownloadingStatus == .notDownloaded { continue }
                let mod = vals?.contentModificationDate ?? .distantPast, isDir = vals?.isDirectory == true
                if isDir && depth < maxDepth && !skipSubdirs.contains(low) && !fm.fileExists(atPath: child.appendingPathComponent(".git").path) {
                    scan(child, label: "\(label)/\(name)", depth: depth + 1, maxDepth: maxDepth)
                }
                documents.append((mod, DeviceFileProjectPayload(
                    name: MacContextScrubber.cleanText(name, maxChars: 110), kind: isDir ? "folder" : "document",
                    folder: MacContextScrubber.cleanText(label, maxChars: 70), modifiedIso: mod > .distantPast ? MacIO.iso(mod) : "",
                    detail: ext, readmeExcerpt: extractDocumentExcerpt(child, ext: ext, isDir: isDir, size: vals?.fileSize ?? 0)
                )))
            }
        }
        for (l, u, d) in roots { scan(u, label: l, depth: 1, maxDepth: d) }
        return Array(projects.prefix(40).map { $0.toPayload() }) + Array(documents.sorted { $0.date > $1.date }.prefix(120).map(\.item))
    }

    private static let strategicDocTokens = [
        "board", "deck", "strategy", "roadmap", "plan", "budget", "forecast", "runway", "financial",
        "model", "kpi", "metrics", "investor", "pitch", "contract", "agreement", "term", "pricing",
        "hiring", "okr", "memo", "proposal", "q1", "q2", "q3", "q4", "summary", "review",
    ]

    private static func isStrategicExecutiveDocument(_ url: URL, ext: String) -> Bool {
        if ["pptx", "xlsx", "key", "numbers"].contains(ext) { return true }
        let low = url.lastPathComponent.lowercased()
        return strategicDocTokens.contains(where: low.contains)
    }

    private static func extractDocumentExcerpt(_ url: URL, ext: String, isDir: Bool, size: Int) -> String {
        let isStrategic = isStrategicExecutiveDocument(url, ext: ext)
        let maxChars = isStrategic ? 2_400 : 1_100
        func pdfText(_ u: URL, maxPages: Int) -> String {
            guard let pdf = PDFDocument(url: u), pdf.pageCount > 0 else { return "" }
            let count = pdf.pageCount
            var pageIndices: [Int] = []
            if count <= maxPages {
                pageIndices = Array(0..<count)
            } else {
                // Sample opening summary pages, keyword-rich risk/financial/terms pages, and closing pages.
                let headCount = min(6, maxPages / 2)
                pageIndices.append(contentsOf: 0..<headCount)
                let keywords = ["risk", "budget", "runway", "burn", "revenue", "arr", "mrr", "milestone", "decision", "term", "pricing", "timeline", "total", "summary", "action"]
                let tailStart = max(headCount, count - 3)
                for p in headCount..<tailStart where pageIndices.count < maxPages - 3 {
                    let raw = (pdf.page(at: p)?.string ?? "").lowercased()
                    if keywords.contains(where: raw.contains) { pageIndices.append(p) }
                }
                for p in tailStart..<count where !pageIndices.contains(p) { pageIndices.append(p) }
            }
            let joined = pageIndices.compactMap { idx -> String? in
                guard let txt = pdf.page(at: idx)?.string?.trimmingCharacters(in: .whitespacesAndNewlines), !txt.isEmpty else { return nil }
                return "[p\(idx + 1)] \(txt)"
            }.joined(separator: " | ")
            return joined.isEmpty ? "" : (MacContextScrubber.cleanMessageSnippet(joined, maxChars: maxChars) ?? "")
        }
        if isDir {
            let p = url.appendingPathComponent("QuickLook/Preview.pdf")
            return ["pages", "numbers", "key"].contains(ext) && FileManager.default.isReadableFile(atPath: p.path) ? pdfText(p, maxPages: isStrategic ? 10 : 4) : ""
        }
        guard size > 0 else { return "" }
        if Set(["md", "markdown", "txt", "org", "csv", "tsv", "json", "yaml", "yml", "toml"]).contains(ext), size <= 256 * 1024, let t = try? String(contentsOf: url, encoding: .utf8) {
            return MacContextScrubber.cleanMessageSnippet(t, maxChars: maxChars) ?? ""
        }
        if ext == "pptx", size <= 16 * 1024 * 1024 {
            return extractPPTXExcerpt(url, maxChars: maxChars)
        }
        if ext == "xlsx", size <= 16 * 1024 * 1024 {
            return extractXLSXExcerpt(url, maxChars: maxChars)
        }
        let docType: (NSAttributedString.DocumentType, Int)? = switch ext {
        case "rtf": (.rtf, 512 * 1024); case "docx": (.officeOpenXML, 4 * 1024 * 1024); case "doc": (.docFormat, 4 * 1024 * 1024); default: nil
        }
        if let (dt, maxB) = docType, size <= maxB, let a = try? NSAttributedString(url: url, options: [.documentType: dt], documentAttributes: nil) {
            return MacContextScrubber.cleanMessageSnippet(a.string, maxChars: maxChars) ?? ""
        }
        return (ext == "pdf" && size <= 12 * 1024 * 1024) ? pdfText(url, maxPages: isStrategic ? 12 : 6) : ""
    }

    /// Pure-Swift OOXML `.pptx` slide text extractor (decks, roadmaps, board/client presentations).
    public static func extractPPTXExcerpt(_ url: URL, maxChars: Int = 2_400) -> String {
        guard let data = try? Data(contentsOf: url, options: .mappedIfSafe) else { return "" }
        let entries = readZipEntries(data, maxEntries: 28) { name in
            name.hasPrefix("ppt/slides/slide") && name.hasSuffix(".xml")
        }.sorted { lhs, rhs in
            let li = Int(lhs.name.filter(\.isNumber)) ?? Int.max
            let ri = Int(rhs.name.filter(\.isNumber)) ?? Int.max
            return li != ri ? li < ri : lhs.name < rhs.name
        }
        var slides: [String] = []
        for entry in entries.prefix(24) {
            guard let xml = String(data: entry.data, encoding: .utf8) else { continue }
            let text = stripXMLTags(xml)
            let num = Int(entry.name.filter(\.isNumber)) ?? (slides.count + 1)
            if !text.isEmpty { slides.append("[S\(num)] \(text)") }
        }
        guard !slides.isEmpty else { return "" }
        return MacContextScrubber.cleanMessageSnippet(slides.joined(separator: " | "), maxChars: maxChars) ?? ""
    }

    /// Pure-Swift OOXML `.xlsx` extractor: reads sheet names (`workbook.xml`), shared strings
    /// (`sharedStrings.xml`), AND actual numeric + text table rows from `xl/worksheets/sheet1..3.xml`
    /// so runway, burn, revenue, budget, and hiring models keep their real numbers!
    public static func extractXLSXExcerpt(_ url: URL, maxChars: Int = 2_400) -> String {
        guard let data = try? Data(contentsOf: url, options: .mappedIfSafe) else { return "" }
        let entries = readZipEntries(data, maxEntries: 12) { name in
            name == "xl/workbook.xml"
                || name == "xl/sharedStrings.xml"
                || (name.hasPrefix("xl/worksheets/sheet") && name.hasSuffix(".xml"))
        }
        var sheetNames: [String] = []
        if let wb = entries.first(where: { $0.name == "xl/workbook.xml" }),
           let xml = String(data: wb.data, encoding: .utf8)
        {
            sheetNames = Array(extractXMLAttributeValues(xml, element: "sheet", attribute: "name").prefix(12))
        }

        var sharedStrings: [String] = []
        if let ss = entries.first(where: { $0.name == "xl/sharedStrings.xml" }),
           let xml = String(data: ss.data, encoding: .utf8)
        {
            sharedStrings = parseXLSXSharedStrings(xml)
        }

        var parts: [String] = []
        if !sheetNames.isEmpty {
            parts.append("Sheets: \(sheetNames.joined(separator: ", "))")
        }

        let worksheets = entries.filter { $0.name.hasPrefix("xl/worksheets/sheet") }.sorted { lhs, rhs in
            let li = Int(lhs.name.filter(\.isNumber)) ?? Int.max
            let ri = Int(rhs.name.filter(\.isNumber)) ?? Int.max
            return li != ri ? li < ri : lhs.name < rhs.name
        }
        for (idx, ws) in worksheets.prefix(3).enumerated() {
            guard let xml = String(data: ws.data, encoding: .utf8) else { continue }
            let rows = parseXLSXWorksheetRows(xml, sharedStrings: sharedStrings, maxRows: 24)
            if !rows.isEmpty {
                let label = idx < sheetNames.count ? sheetNames[idx] : "Sheet\(idx + 1)"
                parts.append("[\(label)] \(rows.joined(separator: " ; "))")
            }
        }
        if parts.count <= 1 && !sharedStrings.isEmpty {
            parts.append("Labels: \(sharedStrings.prefix(80).joined(separator: ", "))")
        }
        guard !parts.isEmpty else { return "" }
        return MacContextScrubber.cleanMessageSnippet(parts.joined(separator: " | "), maxChars: maxChars) ?? ""
    }

    private static func parseXLSXSharedStrings(_ xml: String) -> [String] {
        guard let regex = try? NSRegularExpression(pattern: "<si\\b[^>]*>([\\s\\S]*?)</si>") else { return [] }
        let ns = xml as NSString
        return regex.matches(in: xml, range: NSRange(location: 0, length: min(ns.length, 400_000))).prefix(1000).map { m in
            stripXMLTags(ns.substring(with: m.range(at: 1)))
        }
    }

    private static func parseXLSXWorksheetRows(_ xml: String, sharedStrings: [String], maxRows: Int) -> [String] {
        guard let rowRx = try? NSRegularExpression(pattern: "<row\\b[^>]*>([\\s\\S]*?)</row>"),
              let cellRx = try? NSRegularExpression(pattern: "<c\\b([^>]*)>([\\s\\S]*?)</c>"),
              let valRx = try? NSRegularExpression(pattern: "<v[^>]*>([^<]*)</v>"),
              let inlineRx = try? NSRegularExpression(pattern: "<t[^>]*>([^<]*)</t>")
        else { return [] }
        let ns = xml as NSString
        let scanRange = NSRange(location: 0, length: min(ns.length, 350_000))
        var outRows: [String] = []
        for rm in rowRx.matches(in: xml, range: scanRange) {
            if outRows.count >= maxRows { break }
            let rowBody = ns.substring(with: rm.range(at: 1))
            let rNS = rowBody as NSString
            var cells: [String] = []
            for cm in cellRx.matches(in: rowBody, range: NSRange(location: 0, length: rNS.length)) where cells.count < 8 {
                let attrs = rNS.substring(with: cm.range(at: 1))
                let inner = rNS.substring(with: cm.range(at: 2))
                let iNS = inner as NSString
                let isShared = attrs.contains("t=\"s\"")
                let isInline = attrs.contains("t=\"inlineStr\"")
                var value = ""
                if isInline, let tm = inlineRx.firstMatch(in: inner, range: NSRange(location: 0, length: iNS.length)) {
                    value = stripXMLTags(iNS.substring(with: tm.range(at: 1)))
                } else if let vm = valRx.firstMatch(in: inner, range: NSRange(location: 0, length: iNS.length)) {
                    let rawV = iNS.substring(with: vm.range(at: 1)).trimmingCharacters(in: .whitespacesAndNewlines)
                    if isShared, let sIdx = Int(rawV), sIdx >= 0, sIdx < sharedStrings.count {
                        value = sharedStrings[sIdx]
                    } else if let num = Double(rawV), num.isFinite {
                        value = abs(num - num.rounded()) < 0.0001
                            ? String(Int64(num.rounded()))
                            : String(format: "%.2f", num)
                    } else {
                        value = rawV
                    }
                }
                if !value.isEmpty { cells.append(String(value.prefix(48))) }
            }
            if !cells.isEmpty { outRows.append(cells.joined(separator: ": ")) }
        }
        return outRows
    }

    /// Minimal, bounded ZIP central-directory reader supporting stored (0) and deflate (8) entries.
    private static func readZipEntries(_ data: Data, maxEntries: Int = 16, matching: (String) -> Bool) -> [(name: String, data: Data)] {
        guard data.count >= 22 else { return [] }
        let searchFloor = max(0, data.count - 65_557)
        var eocdOffset: Int?
        var pos = data.count - 22
        while pos >= searchFloor {
            if MacIO.readUInt32LE(data, at: pos) == 0x0605_4b50 {
                eocdOffset = pos
                break
            }
            pos -= 1
        }
        guard let eocd = eocdOffset else { return [] }
        let entryCount = Int(MacIO.readUInt16LE(data, at: eocd + 10))
        let cdOffset = Int(MacIO.readUInt32LE(data, at: eocd + 16))
        guard cdOffset >= 0, cdOffset < data.count else { return [] }

        var cursor = cdOffset
        var out: [(String, Data)] = []
        for _ in 0..<min(entryCount, 512) {
            guard cursor + 46 <= data.count, MacIO.readUInt32LE(data, at: cursor) == 0x0201_4b50 else { break }
            let method = MacIO.readUInt16LE(data, at: cursor + 10)
            let compSize = Int(MacIO.readUInt32LE(data, at: cursor + 20))
            let uncompSize = Int(MacIO.readUInt32LE(data, at: cursor + 24))
            let nameLen = Int(MacIO.readUInt16LE(data, at: cursor + 28))
            let extraLen = Int(MacIO.readUInt16LE(data, at: cursor + 30))
            let commentLen = Int(MacIO.readUInt16LE(data, at: cursor + 32))
            let localOff = Int(MacIO.readUInt32LE(data, at: cursor + 42))
            let nameEnd = cursor + 46 + nameLen
            guard nameEnd <= data.count else { break }
            let name = String(data: data[(cursor + 46)..<nameEnd], encoding: .utf8) ?? ""
            cursor = nameEnd + extraLen + commentLen

            guard matching(name), compSize > 0, uncompSize > 0, uncompSize <= 2 * 1024 * 1024,
                  localOff >= 0, localOff + 30 <= data.count,
                  MacIO.readUInt32LE(data, at: localOff) == 0x0403_4b50 else { continue }
            let localNameLen = Int(MacIO.readUInt16LE(data, at: localOff + 26))
            let localExtraLen = Int(MacIO.readUInt16LE(data, at: localOff + 28))
            let payloadStart = localOff + 30 + localNameLen + localExtraLen
            let payloadEnd = payloadStart + compSize
            guard payloadEnd <= data.count else { continue }
            let slice = data[payloadStart..<payloadEnd]
            if method == 0 {
                out.append((name, Data(slice)))
            } else if method == 8, let decoded = MacIO.decompress(Data(slice), algorithm: COMPRESSION_ZLIB, capacity: uncompSize + 64) {
                out.append((name, decoded))
            }
            if out.count >= maxEntries { break }
        }
        return out
    }

    private static func stripXMLTags(_ xml: String) -> String {
        var out = ""
        out.reserveCapacity(min(xml.count, 4096))
        var inTag = false
        var lastWasSpace = true
        for ch in xml {
            if ch == "<" {
                inTag = true
                if !lastWasSpace { out.append(" "); lastWasSpace = true }
            } else if ch == ">" {
                inTag = false
            } else if !inTag {
                if ch.isWhitespace || ch.isNewline {
                    if !lastWasSpace { out.append(" "); lastWasSpace = true }
                } else {
                    out.append(ch); lastWasSpace = false
                }
                if out.count >= 4000 { break }
            }
        }
        return out
            .replacingOccurrences(of: "&amp;", with: "&")
            .replacingOccurrences(of: "&lt;", with: "<")
            .replacingOccurrences(of: "&gt;", with: ">")
            .replacingOccurrences(of: "&quot;", with: "\"")
            .replacingOccurrences(of: "&apos;", with: "'")
            .trimmingCharacters(in: .whitespacesAndNewlines)
    }

    private static func extractXMLAttributeValues(_ xml: String, element: String, attribute: String) -> [String] {
        let pattern = "<\(element)\\b[^>]*\\b\(attribute)=\"([^\"]+)\""
        guard let regex = try? NSRegularExpression(pattern: pattern) else { return [] }
        let ns = xml as NSString
        return regex.matches(in: xml, range: NSRange(location: 0, length: ns.length)).compactMap { m in
            guard m.numberOfRanges >= 2 else { return nil }
            let val = ns.substring(with: m.range(at: 1)).trimmingCharacters(in: .whitespacesAndNewlines)
            return val.isEmpty ? nil : val
        }
    }

    static func parseGitRemoteSlug(_ configURL: URL) -> String {
        for line in ((try? String(contentsOf: configURL, encoding: .utf8)) ?? "").split(whereSeparator: \.isNewline) {
            let t = line.trimmingCharacters(in: .whitespaces)
            guard t.lowercased().hasPrefix("url"), let eq = t.firstIndex(of: "=") else { continue }
            var val = t[t.index(after: eq)...].trimmingCharacters(in: .whitespaces)
            if val.hasSuffix(".git") { val = String(val.dropLast(4)) }
            if let u = URL(string: val), let h = u.host { return MacContextScrubber.cleanText("\(h)/\(u.path.trimmingCharacters(in: CharacterSet(charactersIn: "/")))", maxChars: 80) }
            if let at = val.firstIndex(of: "@"), let c = val.firstIndex(of: ":"), c > at { return MacContextScrubber.cleanText("\(val[val.index(after: at)..<c])/\(val[val.index(after: c)...])", maxChars: 80) }
        }
        return ""
    }
}
#endif
