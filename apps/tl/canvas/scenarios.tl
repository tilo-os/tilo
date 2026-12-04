// Populated library with sample artworks and an opened artwork.
scenario "a library with artworks" {
    let study = invoke(add_sample(library, "study"))
    invoke(add_sample(library, "chart"))
    invoke(add_sample(library, "strokes"))
}
