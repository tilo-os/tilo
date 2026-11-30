/// A window of three places the shell draws itself: three searches, each page the shell's own
/// heading and matches, so a tab choice between them is the swap alone.
scenario "a window of several searches" -> Layout {
    let v = viewing
    v.style = "so.tilo.shell:strips"
    let a = root Layout
    let row = a_workspace(a, "Main")
    let group = a_strip(a, row, "Searches", 667)
    a_query_place_at(a, group, "p-0", "quarterly plan")
    a_query_place_at(a, group, "p-1", "standups")
    a_query_place_at(a, group, "p-2", "monday")
    let single = a_strip(a, row, "Terminal", 667)
    a_foreign_place(a, single, 3, "A terminal")
    a.front = group
    a
}
