/// A result with a long title, a description and a download that can be retried.
scenario "previewing a book" {
    let lib = root Library
    lib.online_query = "Ada Ferrer"
    lib.found.insert(
        Found(
            title: "The Tide Glass and Other Stories from the Northern Coast",
            author: "Ada Ferrer",
            language: "en",
            summary: "A glass washed up on the beach holds a memory of the sea. Three friends follow its trail from the winter harbour to a lighthouse at the end of the coast.",
            subjects: "Short stories · Sea stories",
            url: "https://www.gutenberg.org/ebooks/1.epub",
            query: "Ada Ferrer",
            download_failed: true,
        ),
    )
}
