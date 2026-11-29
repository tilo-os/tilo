app so.tilo.template.graph "Places" (icon: .layout_grid, category: .utility)

// Graph: places and views composed into one window.
//
// A place is a way into the window that a link, the palette, a press and an agent open alike
// (`on show pages "Pages"`). A view that stands on its own is called by name with its own
// arguments, so it composes like a function and can be shown again anywhere, inside another
// app's window too. What is durable goes through the resource: the pages live in the notebook's
// record, while which place the window shows is the window's own state.

/// One page of the notebook.
type Page {
    title: Text
}

/// The notebook: the pages it holds.
type Notebook (label: "Notebook") {
    pages: Collection<Page>
}

root Notebook

default view window for Notebook

/// Starts a page in the notebook.
primary action add_page(nb: Notebook, title: Text (label: "Title of the new page")) -> Page (
    icon: .plus,
    label: "New page",
    did: "started {title}",
) {
    require title.trim() != "" "a page needs a title"
    nb.pages.insert(Page(title: title.trim()))
}

/// The window: the pages, or the About place.
view window(nb: Notebook) {
    // The place in front. Each is a place of the window, so whoever opens the window can open it
    // at either and the shell's Back returns to the pages.
    state place: Text = "pages"
    on show pages "Pages" (icon: .layout_grid): set(place, "pages")
    on show about "About" (icon: .info): set(place, "about")
    ui.NavShell(
        content_kind: .page,
        title: if place == "about" { "About" } else { "Pages" },
        content_key: place,
        can_go_back: place == "about",
    ) {
        on back: set(place, "pages")
        content: {
            page {
                if place == "about" {
                    about()
                } else {
                    pages(nb)
                }
            }
        }
    }
}

/// The pages place: the field for the next page and the pages the notebook holds.
view pages(nb: Notebook) {
    state draft: Text = ""
    row(gap: .related) {
        ui.ControlRow(label: "New page") {
            ui.TextInput(bind: draft, placeholder: "A page's title", fill: 1.0) as draft_input
        }
        button(label: "New page", on: add_page(nb, draft).then(set(draft, ""))) as add_button
    }
    if nb.pages.len() == 0 {
        ui.Text("No pages yet. Start one above.", secondary: true) as empty
    }
    for page in nb.pages {
        ui.Text(page.title)
    }
}

/// A view of its own, shown by the About place.
view about() {
    stack(gap: .related) {
        ui.Text("About this app", role: .heading) as about_title
        ui.Text("The pages and About are places of one window: a link, the palette and an agent open either, and Back returns to the pages.") as about_body
    }
}

/// A notebook with two pages, for a screenshot.
scenario "two pages" {
    let nb = root Notebook
    invoke(add_page(nb, "Atlas"))
    invoke(add_page(nb, "Borealis"))
}
