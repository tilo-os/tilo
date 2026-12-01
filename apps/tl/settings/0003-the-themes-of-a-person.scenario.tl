/// A person with two themes of their own, made by the appearance's own actions as Settings makes
/// them: Sand, started from Tilo's light look and neutral, and Harbour, imported as Export saves
/// a theme, tinted and shown in dark mode. The Themes page lists both, and a row opens the
/// editor with its Tinted hue.
scenario "the themes of a person" {
    let a = settings.appearance
    settings.new_theme(a, id: "sand", base: "tilo-light")
    settings.import_theme(
        a,
        id: "harbour",
        document: json.encode(
            settings.ThemeRecord(
                name: "Harbour",
                dark: true,
                high_contrast: false,
                hue: .some(255.0),
                chroma: 0.016,
                surfaces: settings.Surfaces(
                    base: 0.175,
                    content: 0.218,
                    sidebar: 0.198,
                    inspector: 0.198,
                    raised: 0.262,
                    overlay: 0.25,
                ),
                ink: settings.Ink(primary: 0.955, secondary: 0.775, tertiary: 0.665),
                status: settings.Status(
                    danger: settings.StatusTone(lightness: 0.7, chroma: 0.13),
                    warning: settings.StatusTone(lightness: 0.8, chroma: 0.12),
                    success: settings.StatusTone(lightness: 0.74, chroma: 0.12),
                    info: settings.StatusTone(lightness: 0.72, chroma: 0.11),
                ),
                tint: .some(200.0),
                monochrome: false,
                presence: settings.Presence(lightness: 0.74, chroma: 0.14),
                window_radius: 14.0,
                density: 1.0,
                face: "Tilo Sans",
                base_size: 14.0,
                distinct_letters: .none,
                motion: 1.0,
                blur: 24.0,
                tint_opacity: 0.72,
                frosted_strip: true,
                rim_span: 0.55,
                rim_alpha: 0.22,
                hover_alpha: 0.75,
                refraction: 0.0,
                origin: .none,
                findings: [],
            ),
        ),
    )
    settings.use_theme(a, theme: "harbour")
    let s = root Settings
    s.pane = "themes"
}
