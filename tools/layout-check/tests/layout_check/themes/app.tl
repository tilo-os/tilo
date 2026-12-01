app so.tilo.lang.layoutthemes "Theme layouts" (icon: .palette, category: .utility)

use so.tilo.settings.sections as settings

/// The window's root; the themes it lists are the person's, kept by the settings service.
type Shelf {
    title: Text = "Themes"
}

root Shelf

default view themes for Shelf

/// Every theme of the person's own, by its name, as the appearance publishes them.
view themes(s: Shelf) {
    let a = settings.appearance
    stack {
        text(s.title)
        for t in a.themes {
            text(t.name)
        }
    }
}

/// A person with two themes of their own, made by the appearance's own action.
scenario "a person's own themes" {
    let a = settings.appearance
    settings.new_theme(a, id: "harbour", base: "tilo-dark")
    settings.new_theme(a, id: "sand", base: "tilo-light")
}
