/// A populated quarterly budget workbook with formulas, formatted cells, and two sheets.
scenario "a budget sheet" -> Workbook {
    let w = root Workbook
    w.title = "Q4 Budget"
    let q4 = if let first = w.sheets.first() {
        invoke(rename_sheet(w, first, "Q4 Forecast"))
        first
    } else { invoke(new_sheet(w, "Q4 Forecast")) }
    invoke(
        set_cells(
            w,
            q4,
            "A1",
            [
                ["Category", "Planned", "Actual", "Variance"],
                ["Infrastructure", "4200", "3890", "=B2-C2"],
                ["Design & Brand", "2500", "2450", "=B3-C3"],
                ["Community", "1800", "1620", "=B4-C4"],
                ["Total", "=SUM(B2:B4)", "=SUM(C2:C4)", "=SUM(D2:D4)"],
            ],
        ),
    )
    invoke(toggle_bold(w, q4, "A1:D1"))
    invoke(toggle_bold(w, q4, "A5:D5"))
    invoke(new_sheet(w, "Notes"))
    w
}
