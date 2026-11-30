/// The desktop style's own settings, over the shell they change.
scenario "the desktop style's settings" -> Layout {
    stage(styles.installed, shell_styles("so.tilo.shell:desktop"))
    a_style_settings("so.tilo.shell:desktop")
}
