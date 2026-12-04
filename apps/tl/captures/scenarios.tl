// Populated captures markup session with annotations.
scenario "a capture being marked up" {
    invoke(add_stroke(markup, "pen", "#f4545c", 4.0, [120.0, 140.0, 260.0, 180.0, 340.0, 220.0]))
    invoke(add_stroke(markup, "arrow", "#52a0ff", 4.0, [400.0, 300.0, 220.0, 190.0]))
}
