/// The data group, over a release a team is working on.
scenario "data" {
    let g = root Gallery
    invoke(note_change(g, "Rewrote the summary"), by: person("Ada"), at: 2026-06-30T08:42Z)
    invoke(note_change(g, "Added the screenshots"), by: agent("Scout"), at: 2026-06-30T09:05Z)
}
