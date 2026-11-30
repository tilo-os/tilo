/// The frameless style's own settings, over the places they change.
scenario "the frameless style's settings" -> Layout {
    // The note has its point on the canvas, so the shot shows the style the panel belongs to
    // standing behind it.
    stage(styles.installed, shell_styles("so.tilo.shell:frameless"))
    stage(settings.agent_models, agent_models())
    let a = a_style_settings("so.tilo.shell:frameless")
    if let strip = a.strips.first() {
        strip.canvas_x = 0
        strip.canvas_y = 0
        strip.canvas_width = 1100
        strip.canvas_height = 1200
        strip.placed = true
    }
    a
}
