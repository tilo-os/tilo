/// A populated video editor project with a title clip, a Bauhaus shape clip, and a marker on the timeline.
scenario "a project on the timeline" -> Editor {
    let e = root Editor
    let p = new_project(e)
    rename_project(p, "Launch Teaser")
    add_title(p, "Introducing Tilo", 0.0)
    add_shape(p, "circle", 3.5)
    add_marker(p, 2.0)
    clear_trouble(p)
    open_project(e, p)
    e
}
