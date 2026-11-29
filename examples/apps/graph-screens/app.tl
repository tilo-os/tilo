app so.tilo.example.graph-screens "Graph Screens" (icon: .layout_grid, category: .development)

// Graph screens: screens as places, pieces as views, state as a resource.
//
// The window has two screens, the projects and About. Each is a place of the window (`on show
// about "About"`): the window's router, which a press, the palette and an agent all reach the
// same way. Opening the window at `about` is a published way in, so an agent asked to show the
// About screen takes the window there exactly as the link does, and the shell's Back returns.
//
// A piece of a screen that stands on its own is a view of its own, called by name with its own
// arguments: the project summary here. A view composes like a function, and can be shown again
// anywhere, inside another app's window too.
//
// What is durable goes through the resource: the draft name and the projects made from it are
// stored, synced and undoable, and creating one is an action anyone can invoke.
/// One project made.
type Project {
    name: Text
}

/// The draft of the next project's name, and the projects made. Stored, synced and undoable; the
/// screen shown is the window's own.
type Projects {
    /// The name being typed for the next project.
    draft: Text = ""
    projects: Collection<Project>
}

root Projects

default view window for Projects

/// Makes a project from the draft, and clears the draft for the next one.
primary action create(p: Projects) -> Project (icon: .plus, label: "Create a project") {
    require p.draft.trim() != "" "A project needs a name"
    let made = p.projects.insert(Project(name: p.draft.trim()))
    p.draft = ""
    made
}

/// The window: the projects screen, or About.
view window(p: Projects) {
    // The screen in front: `main` or `about`. Each is a place of the window, so whoever opens the
    // window can open it at either.
    state screen: Text = "main"
    on show main "Projects" (icon: .layout_grid): set(screen, "main")
    on show about "About" (icon: .info): set(screen, "about")
    ui.NavShell(
        content_kind: .page,
        title: if screen == "about" { "About" } else { "Projects" },
        content_key: screen,
        can_go_back: screen == "about",
    ) {
        on back: set(screen, "main")
        content: {
            page {
                if screen == "about" {
                    ui.Text(
                        "A second screen: a place of the window, which a link, the palette and an agent open alike.",
                    ) as about_body
                    ui.Button("Back", icon: .arrow_left) {
                        on press: set(screen, "main")
                    } as back
                } else {
                    ui.Text(
                        "This screen and About are places of one window: the link below opens the other.",
                    ) as introduction
                    ui.Button("About this app", icon: .info) {
                        on press: set(screen, "about")
                    } as open_about
                    project_summary(
                        "A view of its own",
                        "This heading and this line come from the project_summary view, called by name with its own arguments.",
                    )
                    project_form(p)
                }
            }
        }
    }
}

/// A piece that stands on its own: a heading and a line under it.
view project_summary(title: Text, detail: Text) {
    stack(gap: .related) {
        ui.Text(title, role: .heading) as title
        ui.Text(detail) as detail
    }
}

/// The draft of the next project, what it will be called, Create, and the projects made.
view project_form(p: Projects) {
    ui.TextInput(bind: p.draft, placeholder: "Project name") as name
    ui.Text(p.draft, role: .caption, secondary: true) as preview
    ui.Button("Create", icon: .plus, role: .primary) {
        on press: create(p)
    } as create
    for project in p.projects {
        ui.Text(project.name)
    }
}

/// A list with two projects made, and a third being named.
scenario "two projects" {
    let p = root Projects
    p.draft = "Atlas"
    create(p)
    p.draft = "Borealis"
    create(p)
    p.draft = "Comet"
}
