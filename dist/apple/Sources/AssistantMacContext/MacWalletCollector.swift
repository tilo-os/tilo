#if os(macOS)
import Foundation
import TiloLive

/// Read-only collector for Apple Pay transactions, Wallet passes, and orders.
/// PRIVACY INVARIANT: Never reads PANs, suffixes, serial numbers, or auth tokens.
public enum MacWalletCollector {
    private static let passKitAmountScale = 10_000.0

    public static func defaultPassesDBPath(homeDirectory: URL = FileManager.default.homeDirectoryForCurrentUser) -> String {
        homeDirectory.appendingPathComponent("Library/Passes/passes23.sqlite").path
    }

    public static func defaultFinanceLocalDBPath(homeDirectory: URL = FileManager.default.homeDirectoryForCurrentUser) -> String {
        homeDirectory.appendingPathComponent("Library/Finance/finance_local.db").path
    }

    public static func collectWalletSignals(
        passesDBPath: String,
        financeLocalDBPath: String? = nil,
        sourceTag: String = "Mac",
        now: Date = Date()
    ) -> [String] {
        var signals = collectPassesSQLite(dbPath: passesDBPath, sourceTag: sourceTag, now: now)
        if let financePath = financeLocalDBPath {
            signals.append(contentsOf: collectFinanceOrdersSQLite(dbPath: financePath, now: now))
        }
        var seen = Set<String>()
        var deduped: [String] = []
        for s in signals {
            let clean = MacContextScrubber.cleanText(s, maxChars: 200)
            if !clean.isEmpty, seen.insert(clean.lowercased()).inserted {
                deduped.append(clean)
                if deduped.count >= 48 { break }
            }
        }
        return deduped
    }

    private static func collectPassesSQLite(dbPath: String, sourceTag: String, now: Date) -> [String] {
        SQLiteSnapshot.with(dbPath, default: []) { snap in
            var out: [String] = []
            let cutoff90d = MacIO.appleCutoff(now, days: 90)
            let cutoff21d = MacIO.appleCutoff(now, days: 30)
            let nowApple = MacIO.appleCutoff(now, days: 0)

            // 1. Apple Pay transactions (last 90d)
            let txCols = snap.hasTable("payment_transaction") ? snap.tableColumns("payment_transaction") : []
            if txCols.contains("transaction_date") {
                let hasMaps = snap.hasTable("maps_merchant") && txCols.contains("maps_merchant_pid")
                struct MerchantAgg {
                    var name: String, count = 0, totalAmount = 0.0
                    var currency = "", category = "", locality = ""
                    var recurring = false, lastDate = Date.distantPast
                }
                var byCurrency: [String: (count: Int, total: Double)] = [:]
                var byMerchant: [String: MerchantAgg] = [:]
                var localities: [String: Int] = [:], transitRoutes: [String: Int] = [:]
                var recentPayments: [String] = []
                var txCount = 0

                let sql = """
                    SELECT \(SQLiteSnapshot.col(txCols, "merchant_name", "COALESCE(pt.merchant_name, '')")),
                           \(SQLiteSnapshot.col(txCols, "merchant_raw_name", "COALESCE(pt.merchant_raw_name, '')")),
                           \(hasMaps ? "COALESCE(mm.name, '')" : "''"),
                           \(SQLiteSnapshot.col(txCols, "amount", "pt.amount", fallback: "NULL")),
                           \(SQLiteSnapshot.col(txCols, "currency_code", "COALESCE(pt.currency_code, '')")),
                           \(SQLiteSnapshot.col(txCols, "merchant_industry_category", "COALESCE(pt.merchant_industry_category, '')")),
                           \(SQLiteSnapshot.col(txCols, "locality", "COALESCE(pt.locality, '')")),
                           \(SQLiteSnapshot.col(txCols, "recurring", "COALESCE(pt.recurring, 0)", fallback: "0")),
                           pt.transaction_date,
                           \(SQLiteSnapshot.col(txCols, "start_station", "COALESCE(pt.start_station, '')")),
                           \(SQLiteSnapshot.col(txCols, "end_station", "COALESCE(pt.end_station, '')"))
                    FROM payment_transaction pt
                    \(hasMaps ? "LEFT JOIN maps_merchant mm ON mm.pid = pt.maps_merchant_pid" : "")
                    WHERE pt.transaction_date >= \(cutoff90d)
                    ORDER BY pt.transaction_date DESC LIMIT 250
                    """
                snap.query(sql) { row in
                    let m1 = row.trimmed(0), m2 = row.trimmed(1), m3 = row.trimmed(2)
                    let cur = row.trimmed(4).uppercased(), cat = row.trimmed(5), loc = row.trimmed(6)
                    let startSt = row.trimmed(9), endSt = row.trimmed(10)
                    let ts = row.double(8), isRec = row.int64(7) != 0
                    txCount += 1
                    let date = MacIO.appleDate(ts)
                    let rawAmt = Double(row.int64(3)) / passKitAmountScale
                    let amt = (rawAmt > 0 && rawAmt < 1_000_000) ? rawAmt : 0
                    if !cur.isEmpty {
                        let prev = byCurrency[cur] ?? (0, 0)
                        byCurrency[cur] = (prev.count + 1, prev.total + amt)
                    }
                    if !loc.isEmpty { localities[loc, default: 0] += 1 }
                    if !startSt.isEmpty && !endSt.isEmpty { transitRoutes["\(startSt) -> \(endSt)", default: 0] += 1 }

                    let merchant = MacContextScrubber.cleanText(!m1.isEmpty ? m1 : (!m3.isEmpty ? m3 : m2), maxChars: 60)
                    guard !merchant.isEmpty else { return }
                    let key = merchant.lowercased()
                    var agg = byMerchant[key] ?? MerchantAgg(name: merchant)
                    agg.count += 1; agg.totalAmount += amt
                    if agg.currency.isEmpty, !cur.isEmpty { agg.currency = cur }
                    if agg.category.isEmpty, !cat.isEmpty { agg.category = cat }
                    if agg.locality.isEmpty, !loc.isEmpty { agg.locality = loc }
                    if isRec { agg.recurring = true }
                    if date > agg.lastDate { agg.lastDate = date }
                    byMerchant[key] = agg

                    if ts >= cutoff21d && recentPayments.count < 24 {
                        let amtStr = (amt > 0 && !cur.isEmpty) ? String(format: " %@ %.2f", cur, amt) : ""
                        recentPayments.append("Recent Apple Pay payment (\(sourceTag), \(MacIO.dayISO(date))): \(merchant)\(amtStr)")
                    }
                }
                out.append(contentsOf: recentPayments)
                if txCount > 0 {
                    let totals = byCurrency.sorted { $0.value.count > $1.value.count }.prefix(4).map { cur, st in
                        st.total > 0 ? String(format: "%@ %.2f (%d tx)", cur, st.total, st.count) : "\(cur) (\(st.count) tx)"
                    }.joined(separator: ", ")
                    out.append("Apple Pay (\(sourceTag), 90d): \(totals.isEmpty ? "\(txCount) recent transactions" : totals)")
                }
                for m in byMerchant.values.sorted(by: {
                    ($0.recurring != $1.recurring) ? $0.recurring : ($0.count != $1.count ? $0.count > $1.count : $0.totalAmount > $1.totalAmount)
                }).prefix(10) {
                    var p = ["\(m.count)x"]
                    if m.totalAmount > 0, !m.currency.isEmpty { p.append(String(format: "%@ %.2f", m.currency, m.totalAmount)) }
                    if m.recurring { p.append("recurring") }
                    if !m.category.isEmpty { p.append(m.category) }
                    if !m.locality.isEmpty { p.append(m.locality) }
                    out.append("Apple Pay merchant (\(sourceTag)): \(m.name) (\(p.joined(separator: ", ")))")
                }
                let cities = localities.sorted { $0.value > $1.value }.prefix(5).map { "\($0.key) (\($0.value)x)" }
                if !cities.isEmpty { out.append("Apple Pay locations (\(sourceTag)): \(cities.joined(separator: ", "))") }
                let routes = transitRoutes.sorted { $0.value > $1.value }.prefix(3).map { "\($0.key) (\($0.value)x)" }
                if !routes.isEmpty { out.append("Apple Pay transit (\(sourceTag)): \(routes.joined(separator: ", "))") }
            }

            // 2. Active Wallet passes
            let passCols = snap.hasTable("pass") ? snap.tableColumns("pass") : []
            if passCols.contains("organization_name") {
                let relExpr = SQLiteSnapshot.col(passCols, "relevant_date", "COALESCE(p.relevant_date, 0)", fallback: "0")
                var upcoming: [String] = []
                var orgs: [String: Int] = [:]
                let sql = """
                    SELECT COALESCE(p.organization_name, ''), \(relExpr),
                           \(SQLiteSnapshot.col(passCols, "expiration_date", "COALESCE(p.expiration_date, 0)", fallback: "0")),
                           \(SQLiteSnapshot.col(passCols, "card_type", "COALESCE(p.card_type, 0)", fallback: "0")),
                           \(SQLiteSnapshot.col(passCols, "transit_pass_type", "COALESCE(p.transit_pass_type, 0)", fallback: "0"))
                    FROM pass p
                    WHERE p.organization_name IS NOT NULL AND LENGTH(TRIM(p.organization_name)) > 0
                      \(SQLiteSnapshot.clause(passCols, "voided", "AND COALESCE(p.voided, 0) = 0"))
                      \(SQLiteSnapshot.clause(passCols, "revoked", "AND COALESCE(p.revoked, 0) = 0"))
                    ORDER BY \(relExpr) DESC, p.pid DESC LIMIT 120
                    """
                snap.query(sql) { row in
                    let org = row.clean(0, maxChars: 64)
                    guard !org.isEmpty else { return }
                    let rel = row.double(1), exp = row.double(2)
                    if rel > nowApple - 14 * 86_400 && rel < nowApple + 180 * 86_400 {
                        let kind = row.int64(4) > 0 ? "transit pass" : "pass"
                        upcoming.append("Wallet \(kind) (\(sourceTag)): \(org) (date \(MacIO.dayISO(MacIO.appleDate(rel))))")
                    } else if exp == 0 || exp > nowApple {
                        orgs[row.int64(3) > 0 ? "\(org) [card]" : org, default: 0] += 1
                    }
                }
                out.append(contentsOf: upcoming.prefix(6))
                let summary = orgs.sorted { $0.value != $1.value ? $0.value > $1.value : $0.key < $1.key }
                    .prefix(12).map { $0.value > 1 ? "\($0.key) (\($0.value))" : $0.key }
                if !summary.isEmpty { out.append("Wallet active passes & cards (\(sourceTag)): \(summary.joined(separator: ", "))") }
            }
            return out
        }
    }

    private static func collectFinanceOrdersSQLite(dbPath: String, now: Date) -> [String] {
        SQLiteSnapshot.with(dbPath, default: []) { snap in
            guard snap.hasTable("ZECOMMERCEORDERCONTENT") else { return [] }
            let nowApple = MacIO.appleCutoff(now, days: 0)
            let hasM = snap.hasTable("ZORDERMERCHANT"), hasP = snap.hasTable("ZORDERPAYMENT")
            let hasS = snap.hasTable("ZORDERSHIPPINGFULFILLMENT"), hasR = snap.hasTable("ZORDERRETURNINFO")
            let sql = """
                SELECT \(hasM ? "COALESCE(m.ZHIGHLEVELDOMAIN, '')" : "''"),
                       \(hasP ? "COALESCE(p.ZTOTALAMOUNT, 0)" : "0"),
                       \(hasP ? "COALESCE(p.ZTOTALCURRENCYCODE, '')" : "''"),
                       \(hasS ? "COALESCE(s.ZCARRIER, '')" : "''"),
                       \(hasS ? "COALESCE(s.ZESTIMATEDDELIVERYDATE, 0)" : "0"),
                       \(hasS ? "COALESCE(s.ZDELIVERYDATE, 0)" : "0"),
                       \(hasR ? "COALESCE(r.ZRETURNDEADLINE, 0)" : "0")
                FROM ZECOMMERCEORDERCONTENT o
                \(hasM ? "LEFT JOIN ZORDERMERCHANT m ON m.ZECOMMERCEORDERCONTENT = o.Z_PK" : "")
                \(hasP ? "LEFT JOIN ZORDERPAYMENT p ON p.ZECOMMERCEORDERCONTENT = o.Z_PK" : "")
                \(hasS ? "LEFT JOIN ZORDERSHIPPINGFULFILLMENT s ON s.ZECOMMERCEORDERCONTENT = o.Z_PK" : "")
                \(hasR ? "LEFT JOIN ZORDERRETURNINFO r ON r.ZECOMMERCEORDERCONTENT = o.Z_PK" : "")
                ORDER BY o.ZCREATEDDATE DESC LIMIT 15
                """
            return Array(snap.queryMap(sql) { row -> String? in
                var p: [String] = []
                let domain = row.clean(0, maxChars: 60), total = row.double(1), cur = row.trimmed(2).uppercased()
                let carrier = row.clean(3, maxChars: 40), est = row.double(4), deliv = row.double(5), ret = row.double(6)
                if !domain.isEmpty { p.append(domain) }
                if total > 0 && !cur.isEmpty { p.append(String(format: "%@ %.2f", cur, total)) }
                if !carrier.isEmpty { p.append("via \(carrier)") }
                if deliv > 0 { p.append("delivered \(MacIO.dayISO(MacIO.appleDate(deliv)))") }
                else if est > 0 { p.append("est. delivery \(MacIO.dayISO(MacIO.appleDate(est)))") }
                if ret > nowApple { p.append("return deadline \(MacIO.dayISO(MacIO.appleDate(ret)))") }
                return p.isEmpty ? nil : "Wallet order: \(p.joined(separator: ", "))"
            }.prefix(6))
        }
    }
}
#endif
