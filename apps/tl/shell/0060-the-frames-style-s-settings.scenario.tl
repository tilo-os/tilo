/// The frames style's own settings, over the canvas they change.
scenario "the frames style's settings" -> Layout {
    // The note has its point and size on the canvas, and the styles the device offers are
    // staged, so the shot shows the style the panel belongs to standing behind it and the switch
    // above the settings listing the canvas beside the other three.
    stage(styles.installed, shell_styles("so.tilo.shell:frames"))
    stage(settings.agent_models, agent_models())
    let a = a_style_settings("so.tilo.shell:frames")
    if let strip = a.strips.first() {
        strip.canvas_x = 0
        strip.canvas_y = 0
        strip.canvas_width = 1100
        strip.canvas_height = 1200
        strip.placed = true
    }
    a
}
