/// A fresh video editor project open on the timeline.
scenario "a project on the timeline" -> Editor {
    let e = root Editor
    let p = new_project(e)
    rename_project(p, "Launch Teaser")
    open_project(e, p)
    e
}
