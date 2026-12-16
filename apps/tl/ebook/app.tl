app so.tilo.ebook "Books" (
    icon: .file_text,
    category: .office,
    tagline: "Reads EPUB books, keeping your place",
    keywords: ["book", "books", "ebook", "ebooks", "epub", "read", "reading", "reader", "novel", "library", "highlights", "annotations", "buch", "buecher", "bücher", "lesen", "roman", "bibliothek", "mobi", "apple books", "ibooks", "lesegerät", "lesegeraet", "e-reader", "leser"],
    web: ["gutendex.com", "www.gutenberg.org", "gutenberg.org"],
)

use so.tilo.session as session
use tilo.workspace as workspace

/// A book on the shelf: what its package says about it, where the person is in it, its chapters
/// in reading order, and what they marked in it.
type Book (untitled: "Untitled book") {
    title: Text
    author: Text
    subject: Text
    /// The language the book is written in, for hyphenation.
    language: Text = "en"
    /// The address of the file's content: opening the same file again opens this book.
    source: Text
    catalogue_urls: Set<Text>
    /// The address of its cover's picture, when the package carries one.
    cover: Text = ""
    favorites: Set<Actor>
    archived_by: Set<Actor>
    groups: Set<Text>
    added: Date
    imported_at: Option<Time> = .none
    chapters: Collection<Chapter>
    /// Relative lengths in reading order. Shelf cards never open chapter bodies.
    lengths: List<Int>
    marks: Collection<Mark>
    /// Where each member is in the book: one record per reader, changed as they read and kept
    /// with its history, so what a person read follows them across their devices and no one
    /// else's reading shows in theirs.
    progress: Collection<Progress>
}

/// One chapter of a book: what the contents call it, and its words.
type Chapter (untitled: "Chapter") {
    title: Text
    body: RichText
    /// The book it is a chapter of: a search that finds a passage opens it with the book a step
    /// away.
    book: Option<Book>
}

/// A passage a person marked, as the anchor a page shows it at: the block it is in, its first
/// and last character in that block's words, and the words themselves. A bookmark anchors to
/// where a page begins; a note and a comment carry what they say; a comment stands on the
/// highlight it is about.
type Mark (title: excerpt) {
    /// `bookmark`, `highlight`, `note` or `comment`.
    kind: Text
    chapter: Int
    block: Int
    start: Int
    end: Int
    excerpt: Text
    color: Text = "#f5d76e"
    /// What a note or a comment says.
    text: RichText
    created: Date
    /// The highlight a comment is about, by its id.
    on: Text = ""
    /// The book the mark is in: a page of it stands one step from the passage.
    book: Option<Book>
    /// The ranges the passage covers, in reading order, each `block, start, end` in threes: one
    /// block's words, or several when it crosses a block.
    pieces: List<Int>

    search {
        filter "Highlights" = kind == "highlight" (icon: .highlighter)
        filter "Notes" = kind == "note" or kind == "comment" (icon: .pencil)
        filter "Bookmarks" = kind == "bookmark" (icon: .bookmark)
    }
}

/// Where one member is in a book.
type Progress {
    /// The reader this record is: each member's is their own.
    who: Actor
    /// The chapter open, counted from 0, the block its page begins at, the page in it, and how
    /// far down the column the continuous mode stands (`0` its top to `1` its foot).
    chapter: Int
    block: Int
    page: Int
    place: Float
    /// Number of pages in the last measured chapter, zero for continuous reading.
    pages: Int = 0
    /// Fraction before the anchored passage. A page-only position has no measurement yet.
    within: Float = -1.0
    /// First visible character within the block. Older positions have only a page.
    character: Int = -1
    last_read: Option<Time> = .none
    /// Whether they finished the book: what the shelf leaves out when it hides finished books.
    finished: Bool = false
    /// When they last read on.
    at: Date
}

/// A page palette a reader can pick: its paper, its ink and the colour a selection takes.
type Scheme (title: name) {
    name: Text
    page: Text
    ink: Text
    accent: Text
    /// A palette the reader ships with: the settings keep it and offer no way to delete it.
    builtin: Bool = false
}

/// A face the page can be set in: a family this device has, the name a person gave it, how
/// large it reads beside the others, and whether it shows in the reader's picker.
type Font (title: name) {
    /// The family the face is set in: `serif`, `mono`, a family the toolkit ships, or one the
    /// device has.
    family: Text
    /// The name a person gave it; empty while it is called what its family is.
    name: Text = ""
    /// The text size this face reads at, a multiple of the page's own, between 0.7 and 1.4.
    size: Float = 1.0
    /// Whether it appears in the reader's face picker.
    shown: Bool = true
    reader_size: Map<Float>
    reader_shown: Map<Bool>
    /// A face the reader ships with: the settings keep it and offer no way to remove it.
    builtin: Bool = false

    search {
        // A face is the reader's setting, not something the workspace holds to find.
        hide family
        hide name
    }
}

/// A book Project Gutenberg answered a search with, waiting to be downloaded.
type Found (title: title) {
    title: Text
    author: Text
    /// The address its EPUB reads at.
    url: Text
    cover: Text = ""
    language: Text
    /// The words it was found for, so a new search takes the old answers away.
    query: Text
    summary: Text = ""
    subjects: Text = ""
    download_failed: Bool = false
}

/// A folder the person chose for the library to watch: every EPUB in it, now or later, becomes
/// a book.
type Watched (title: name) {
    /// The folder as the system's chooser named it, which is what `File.list` reads: a folder no
    /// chooser answered is one no app reads.
    path: Text
    /// What the folder is called where the person chose it, for the settings to show.
    name: Text = ""
    /// The watch this device keeps, so a change to the folder runs the library's scan.
    token: Text = ""
    /// The paths it already gave books for, so a scan reads only what is new.
    given: List<Text>
    scan_failed: Bool = false
    added: Date
}

/// The workspace's library: the books on the shelf, the books an online search found, the page
/// palettes, and how a page is set for the people reading here.
type Library {
    collections: Collection<BookCollection>
    books: Collection<Book>
    found: Collection<Found>
    online_query: Text = ""
    failed_query: Text = ""
    schemes: Collection<Scheme>
    /// The text's size as a multiple of the reading base, between 0.8 and 2.
    text_size: Float = 1.0
    /// The line spacing as a multiple of the face's own, between 0.95 and 1.6.
    line_spacing: Float = 1.2
    /// The face the page is set in.
    face: Text = "serif"
    /// Whether paragraphs are justified like a book's rather than set ragged.
    justified: Bool = false
    animate_turns: Bool = true
    auto_hide: Bool = true
    /// Page margin width: `narrow`, `medium`, or `wide`.
    margin: Text = "medium"
    /// Default reading layout: `paged`, `two_up`, or `continuous`.
    reading_mode: Text = "paged"
    /// The palette chosen, by name; the sepia page where it names none.
    scheme: Text = "Sepia"
    /// The faces the page can be set in: the ones the reader ships with, and the families a
    /// person added from this device.
    fonts: Collection<Font>
    /// The name a palette of the person's own is made under, and its paper and ink colours.
    draft_scheme: Text = ""
    custom_page: Text = "#f5ead6"
    custom_ink: Text = "#33291d"
    /// The folders this device watches for books.
    folders: Collection<Watched>
    /// How the shelf orders its books: `title`, `author`, `recent` (last read), or `added`.
    sort_by: Text = "title"
    /// Whether the shelf leaves out the books a person finished.
    hide_finished: Bool = false
    // Earlier libraries keep their settings as defaults. Each new choice
    // merges independently, including edits from two devices of one reader.
    reader_text_size: Map<Float>
    reader_line_spacing: Map<Float>
    reader_face: Map<Text>
    reader_justified: Map<Bool>
    reader_animate_turns: Map<Bool>
    reader_auto_hide: Map<Bool>
    reader_margin: Map<Text>
    reader_reading_mode: Map<Text>
    reader_scheme: Map<Text>
    reader_sort_by: Map<Text>
    reader_hide_finished: Map<Bool>
    reader_listed: Map<Bool>
    reader_large_covers: Map<Bool>
}

/// A shared collection keeps its identity when its title changes.
type BookCollection (title: name) {
    name: Text
}

action toggle_favorite(b: Book) (icon: .star, did: "changed favorites") {
    if b.favorites.any(w -> w == invoker) {
        b.favorites.remove(invoker)
    } else { b.favorites.add(invoker) }
}

/// Apply one change to the books chosen on this shelf.
action favorite_books(books: List<Book>, favorite: Bool) (did: "changed favorites") {
    for b in books {
        if b.favorites.any(w -> w == invoker) != favorite { toggle_favorite(b) }
    }
}

fn archived(b: Book, who: Actor) -> Bool {
    b.archived_by.any(w -> w == who)
}

action archive_books(books: List<Book>, archive: Bool) (
    icon: .archive,
    did: "updated the archive",
) {
    let changed = books.filter(b -> archive != archived(b, invoker))
    for b in changed {
        if archive { b.archived_by.add(invoker) } else { b.archived_by.remove(invoker) }
    }
    let count = changed.len()
    if count > 1 {
        if archive {
            notice("Archived {count} books", undo: true)
        } else {
            notice("Restored {count} books", undo: true)
        }
    } else if let b = changed.first() {
        if archive {
            notice("Archived “{b.title}”", undo: true)
        } else {
            notice("Restored “{b.title}”", undo: true)
        }
    }
}

action finish_books(books: List<Book>) uses time (did: "marked books finished") {
    for b in books {
        if not finished_by(b, invoker) { set_finished(b, true) }
    }
}

action unread_books(books: List<Book>) (did: "marked books unread") {
    for b in books {
        mark_unread(b)
    }
}

action file_books(books: List<Book>, g: BookCollection, included: Bool) (
    did: "changed a collection",
) {
    for b in books {
        set_membership(b, g, included)
    }
}

/// Save a single change to a shared collection. Untouched books may have
/// moved into or out of it while the picker was open.
action revise_collection(g: BookCollection, added: List<Book>, removed: List<Book>) (
    did: "changed a collection",
) {
    require not added.is_empty() or not removed.is_empty() "Choose books to add or remove"
    file_books(added, g, true)
    file_books(removed, g, false)
}

action collect_books(books: List<Book>, name: Text) (did: "collected books") {
    require name.trim() != "" "A collection needs a name"
    let lib = root Library
    let g = lib.collections.find(c -> c.name.lower() == name.trim().lower())
        ?? new_collection(lib, name)
    file_books(books, g, true)
}

destructive action remove_books(books: List<Book>) (
    label: "Remove books from shared library",
    did: "removed books",
) {
    for b in books {
        remove_book(b)
    }
}

fn toggle_pick(ids: List<Text>, id: Text) -> List<Text> {
    if ids.contains(id) { ids.filter(x -> x != id) } else { [ids, [id]].flat_map(x -> x) }
}

/// Apply just the choices the reader changed, leaving other collections alone.
action organize_books(
    books: List<Book>,
    added: List<BookCollection>,
    removed: List<BookCollection>,
    name: Text,
) (did: "organized books") {
    require not books.is_empty() "These books are no longer in the library"
    if name.trim() != "" {
        let created = new_collection(library, name)
        file_books(books, created, true)
    }
    for g in added {
        file_books(books, g, true)
    }
    for g in removed {
        file_books(books, g, false)
    }
}

/// Make a shared collection before choosing its books.
action new_collection(lib: Library, name: Text) -> BookCollection (
    icon: .folder_plus,
    label: "New collection",
    did: "created a collection",
) {
    require name.trim() != "" "A collection needs a name"
    require not name_taken(lib, "", name) "A collection with this name already exists"
    return lib.collections.insert(BookCollection(name: name.trim()))
}

action collect_book(b: Book, name: Text) (icon: .folder, did: "added a book to a collection") {
    collect_books([b], name)
}

action set_membership(b: Book, collection: BookCollection, included: Bool) (
    did: "changed a book’s collections",
) {
    if included { b.groups.add(collection.id) } else { b.groups.remove(collection.id) }
}

action toggle_collection(b: Book, g: BookCollection) (did: "changed a book’s collections") {
    set_membership(b, g, not b.groups.any(id -> id == g.id))
}

fn name_taken(lib: Library, except: Text, name: Text) -> Bool {
    lib.collections.any(c -> c.id != except and c.name.lower() == name.trim().lower())
}

action rename_collection(g: BookCollection, name: Text) (did: "renamed a collection") {
    require name.trim() != "" "A collection needs a name"
    require not name_taken(library, g.id, name) "A collection with this name already exists"
    g.name = name.trim()
}

destructive action delete_collection(g: BookCollection) (
    label: "Delete collection and keep books",
    did: "deleted a collection",
) {
    let lib = root Library
    for b in lib.books {
        if b.groups.any(id -> id == g.id) { b.groups.remove(g.id) }
    }
    lib.collections.remove(g)
}

root library: Library

default view library for Library

place view bookshelf for Library

default view book_page for Book

default view found_page for Found

default view chapter_page for Chapter

default view mark_page for Mark

row view book_row for Book

row view mark_row for Mark

/// What a new library starts with: the page palettes every reader knows, and the sepia page
/// chosen.
initial action fill(lib: Library) {
    lib.schemes.insert(
        Scheme(name: "Paper", page: "#fcfcfa", ink: "#1b1b1f", accent: "#3a7bd5", builtin: true),
    )
    lib.schemes.insert(
        Scheme(name: "Sepia", page: "#f5ead6", ink: "#33291d", accent: "#9a6b2f", builtin: true),
    )
    lib.schemes.insert(
        Scheme(name: "Slate", page: "#23272e", ink: "#e2e6ee", accent: "#7aa2f7", builtin: true),
    )
    lib.schemes.insert(
        Scheme(name: "Night", page: "#141417", ink: "#e4e0d8", accent: "#8fb8ff", builtin: true),
    )
    lib.schemes.insert(
        Scheme(
            name: "High contrast",
            page: "#000000",
            ink: "#ffffff",
            accent: "#ffe100",
            builtin: true,
        ),
    )
    // The faces every reader knows: the toolkit's reading faces, the plain serif, sans and
    // monospace, and the sizes that set each at the default face's apparent size.
    lib.fonts.insert(Font(family: "serif", size: 1.05, builtin: true))
    lib.fonts.insert(Font(family: "sans", size: 1.0, builtin: true))
    lib.fonts.insert(Font(family: "mono", size: 0.96, builtin: true))
    lib.fonts.insert(Font(family: "libertinus", size: 1.05, builtin: true))
    lib.fonts.insert(Font(family: "literata", size: 0.9, builtin: true))
    lib.fonts.insert(Font(family: "garamond", size: 1.0, builtin: true))
    lib.fonts.insert(Font(family: "source_serif", size: 0.95, builtin: true))
}

/// Adds the EPUB `file` to the shelf and opens it. Its title, author and language are the book's
/// own; each chapter becomes a resource holding its words, so the book is searchable and a
/// reader opens the chapter they are at.
primary action open_book(lib: Library, file: File) -> Book uses time (
    icon: .file_plus,
    opens: ["application/epub+zip", .epub],
    did: "added a book",
) {
    if let held = lib.books.find(b -> b.source == file.url) {
        return held
    }
    let facts = file.book_info()
    let cover = match file.book_cover() {
        .some(picture) => picture.url,
        .none => "",
    }
    let parts = file.book()
    let book = lib.books.insert(
        Book(
            title: facts.get("title") ?? file.name,
            author: facts.get("author") ?? "",
            subject: facts.get("subject") ?? "",
            language: facts.get("language") ?? "en",
            source: file.url,
            cover: cover,
            lengths: parts.map(part -> part.text.len().max(1)),
            added: today,
            imported_at: .some(now),
        ),
    )
    for part in parts {
        let title = part.text.split("\n").first() ?? ""
        book.chapters.insert(Chapter(title: title, body: part, book: book))
    }
    book
}

/// Adds the EPUB files a person dropped on the shelf, each as `open_book` adds it.
action drop_books(lib: Library, files: List<File>) uses time {
    import_books(lib, "", false, files)
}

/// One file chosen in the picker opens for reading. A batch or a drop stays on the shelf.
action import_books(
    lib: Library,
    collection: Text,
    open_single: Bool,
    files: List<File>,
) -> Option<Book> uses time (label: "Add books", did: "added books") {
    require collection == "" or lib.collections.any(g -> g.id == collection) "This collection no longer exists"
    let group = lib.collections.find(g -> g.id == collection)
    let before = lib.books.len()
    let epubs = files.filter(
        f -> f.media == "application/epub+zip" or f.name.lower().ends_with(".epub"),
    )
    for file in epubs {
        let b = open_book(lib, file)
        // Explicitly adding an archived EPUB returns the same copy to this
        // reader's shelf. A folder scan leaves each reader's archive alone.
        if archived(b, invoker) { b.archived_by.remove(invoker) }
        if let g = group { set_membership(b, g, true) }
        if open_single and files.len() == 1 {
            return .some(b)
        }
    }
    let added = lib.books.len() - before
    if epubs.is_empty() {
        notice("Choose EPUB files to add books.", kind: .warning)
    } else if let g = group {
        notice("Books are in “{g.name}”", kind: .success)
    } else if added == 0 {
        notice("Already in your library")
    } else if added == 1 {
        notice("Added one book", kind: .success)
    } else {
        notice("Added {added} books", kind: .success)
    }
    return .none
}

/// Watches the folder the person chose for books: each EPUB it holds, and each that arrives,
/// becomes a book, keeping the person's place as one they opened themselves does. The folder is
/// one the system's chooser answered for this app; a path it did not answer is refused here, as
/// it would be when read.
action watch_folder(lib: Library, path: Text) uses files, time (
    icon: .folder_open,
    did: "watched a folder for books",
) {
    require path.trim() != "" "A folder is watched through the system's chooser"
    let folder = path.trim()
    if lib.folders.any(f -> f.path == folder) {
        return
    }
    // The system opens the folder for the watch only while the person's choice of it stands, so
    // a path no chooser answered records no watch and gives no books.
    match File.watch(folder, "foldered") {
        .ok(token) => {
            let name = match File.stat(folder) {
                .ok(found) => match found {
                    .some(entry) => entry.name,
                    .none => "",
                },
                .err(_) => "",
            }
            lib.folders.insert(Watched(path: folder, name: name, token: token, added: today))
            scan_folder(lib, folder)
        }
        .err(_) => {
            notice("Can’t watch this folder. Check access and try again.", kind: .error)
        }
    }
}

/// Reads the folder `path`'s EPUBs, giving a book to each file the library does not hold yet.
action scan_folder(lib: Library, path: Text) uses files, time {
    if let watched = lib.folders.find(f -> f.path == path) {
        match File.list(path) {
            .ok(entries) => {
                watched.scan_failed = false
                for entry in entries {
                    if not entry.folder
                        and entry.name.lower().ends_with(".epub")
                        and not watched.given.contains(entry.path) {
                        match File.read(entry.path) {
                            .ok(bytes) => {
                                open_book(lib, File.of_bytes(entry.name, bytes))
                                watched.given = [[entry.path], watched.given].flat_map(x -> x)
                            }
                            .err(_) => {
                                watched.scan_failed = true
                            }
                        }
                    }
                }
            }
            .err(_) => {
                watched.scan_failed = true
            }
        }
    }
}

/// Reads every watched folder again: what the platform runs when one of them changes.
action foldered(lib: Library) uses files, time {
    for folder in lib.folders {
        scan_folder(lib, folder.path)
    }
}

/// Takes a book off the shelf, its chapters and marks with it. Reading it again adds it again
/// from its file.
destructive action remove_book(b: Book) (
    label: "Remove book from shared library",
    did: "removed a book",
) {
    library.books.remove(b)
}

/// Gives `b` the title a person reads it by.
action set_title(b: Book, title: Text) (did: "renamed a book") {
    require title.trim() != "" "A book has a title"
    b.title = title.trim()
}

/// Gives `b` its author, or leaves it without one.
action set_author(b: Book, author: Text) (did: "changed a book's author") {
    b.author = author.trim()
}

/// Gives `b` the subject line its card and its shelf filters say.
action set_subject(b: Book, subject: Text) (did: "changed a book's subject") {
    b.subject = subject.trim()
}

/// Sets the language `b` is set in, for its hyphenation.
action set_language(b: Book, language: Text) (did: "changed a book's language") {
    require language.trim() != "" "A book is set in a language"
    b.language = language.trim()
}

/// Puts `picture` on `b` as its cover.
action set_cover(b: Book, picture: File) (did: "changed a book's cover") {
    b.cover = picture.url
}

/// Takes a cover off `b`, so its card draws the book's own art.
action clear_cover(b: Book) (did: "took a book's cover off") {
    b.cover = ""
}

/// Save only the details the reader edited, together in one change.
action save_details(
    b: Book,
    title: Option<Text>,
    author: Option<Text>,
    subject: Option<Text>,
    language: Option<Text>,
    picture: Option<File>,
    remove: Bool,
) (did: "edited book details") {
    if let value = title { set_title(b, value) }
    if let value = author { set_author(b, value) }
    if let value = subject { set_subject(b, value) }
    if let value = language { set_language(b, value) }
    if let file = picture { set_cover(b, file) } else if remove { clear_cover(b) }
}

/// Keep the next chapter's position only when there is a chapter in that direction.
action cross_chapter(b: Book, chapter: Int, step: Int, paged: Bool) uses time {
    let target = chapter + step
    if target >= 0 and target < b.chapters.len() {
        record_at(b, target, 0, 0, if step < 0 and not paged { 1.0 } else { 0.0 })
    }
}

/// Where the person reading is in `b`: their own record, changed in place so its history says
/// where they read and when.
action record_at(b: Book, chapter: Int, block: Int, page: Int, place: Float) uses time {
    if let held = b.progress.find(p -> p.who == invoker) {
        if held.chapter != chapter {
            held.pages = 0
        }
        if held.chapter != chapter or held.block != block {
            held.character = -1
            held.within = -1.0
        }
        held.chapter = chapter
        held.block = block
        held.page = page
        held.place = place
        held.at = today
        held.last_read = .some(now)
        return
    }
    b.progress.insert(
        Progress(
            who: invoker,
            chapter: chapter,
            block: block,
            page: page,
            place: place,
            at: today,
            last_read: .some(now),
        ),
    )
}

/// Where the person reading `b` is: their own progress record.
fn my_progress(b: Book, who: Actor) -> Option<Progress> {
    b.progress.find(p -> p.who == who)
}

/// The chapter the person reading `b` is at, counted from 0.
fn my_chapter(b: Book, who: Actor) -> Int {
    match my_progress(b, who) {
        .some(held) => held.chapter,
        .none => 0,
    }
}

/// The block the page the person reading `b` is at begins at, counted from 0.
fn my_block(b: Book, who: Actor) -> Int {
    match my_progress(b, who) {
        .some(held) => held.block,
        .none => 0,
    }
}

/// The page the person reading `b` is at, counted from 0.
fn my_page(b: Book, who: Actor) -> Int {
    match my_progress(b, who) {
        .some(held) => held.page,
        .none => 0,
    }
}

/// How far down the column the person reading `b` stands.
fn my_place(b: Book, who: Actor) -> Float {
    match my_progress(b, who) {
        .some(held) => held.place,
        .none => 0.0,
    }
}

/// An explicit destination has no text anchor until Reading reports its first visible word.
action seek_to(b: Book, chapter: Int, page: Int, place: Float) {
    record_at(b, chapter.clamp(0, b.chapters.len() - 1), 0, page.max(0), place.clamp(0.0, 1.0))
    if let held = my_progress(b, invoker) {
        held.character = -1
        held.within = -1.0
    }
}

/// Opens `c` in `b`: the contents and where the person is are kept together.
action read_chapter(b: Book, c: Chapter) {
    seek_to(b, b.chapters.index_of(c) ?? 0, 0, 0.0)
}

/// Shows page `page` of the book's open chapter, counted from 0 (a spread in the two-page mode).
action show_page(b: Book, chapter: Int, block: Int, page: Int) {
    record_at(b, chapter, block, page.max(0), 0.0)
}

/// Returns to the marked words even if the chapter has been laid out at a new size.
action show_passage(b: Book, chapter: Int, block: Int, character: Int = 0) {
    require block >= 0 "A passage stands at a block"
    record_at(b, chapter.clamp(0, b.chapters.len() - 1), block, 0, 0.0)
    if let held = my_progress(b, invoker) {
        held.character = character.max(0)
        held.within = -1.0
    }
}

/// How far down the column the person scrolled.
action show_place(b: Book, chapter: Int, block: Int, page: Int, place: Float) {
    record_at(b, chapter, block, page, place.clamp(0.0, 1.0))
}

/// A presented chapter counts as reading even before the first turn.
action measured_chapter(b: Book, chapter: Int, paged: Bool, count: Int) uses time {
    // Older imports acquire their weights once, when someone first reads them.
    if b.lengths.len() != b.chapters.len() {
        b.lengths = b.chapters.map(c -> c.body.text.len().max(1))
    }
    let pages = if paged { count } else { 0 }
    if let held = b.progress.find(p -> p.who == invoker) {
        if held.chapter == chapter and held.pages != pages {
            held.pages = pages
        }
    } else {
        b.progress.insert(
            Progress(
                who: invoker,
                chapter: chapter,
                block: 0,
                page: 0,
                place: 0.0,
                pages: pages,
                last_read: .some(now),
                at: today,
            ),
        )
    }
}

/// A location from Reading includes the character offset and the chapter length.
/// Older windows only reported a block and character.
fn passage_fraction(location: List<Int>) -> Float {
    if let start = location.at(2), total = location.at(3) {
        (start.to_float() / total.max(1).to_float()).clamp(0.0, 1.0)
    } else { -1.0 }
}

/// Save the passage and its layout in one change. Older surfaces report
/// just the first word, without a measured page or scroll position.
action saw_blocks(b: Book, blocks: List<Int>, chapter: Int = -1, place: Float = 0.0) uses time {
    let section = if chapter < 0 { my_chapter(b, invoker) } else { chapter }
    if (blocks.at(4) ?? section) != section {
        return
    }
    let block = blocks.at(0) ?? 0
    if b.lengths.len() != b.chapters.len() {
        b.lengths = b.chapters.map(c -> c.body.text.len().max(1))
    }
    let character = blocks.at(1) ?? -1
    let within = passage_fraction(blocks)
    if let held = my_progress(b, invoker) {
        // A measured passage already has a character and a page count. Writing
        // a page-only position first would clear both before restoring them.
        if held.chapter != section or blocks.at(5) != .none {
            let page = (blocks.at(5) ?? 0).max(0)
            let pages = (blocks.at(6) ?? 0).max(0)
            let at = place.clamp(0.0, 1.0)
            if held.chapter != section {
                held.chapter = section
            }
            if held.page != page {
                held.page = page
            }
            if held.pages != pages {
                held.pages = pages
            }
            if held.place != at {
                held.place = at
            }
        }
        if held.block != block {
            held.block = block
        }
        if held.character != character {
            held.character = character
        }
        if held.within != within {
            held.within = within
        }
        if held.at != today {
            held.at = today
        }
        held.last_read = .some(now)
    } else {
        b.progress.insert(
            Progress(
                who: invoker,
                chapter: section,
                block: block,
                character: character,
                within: within,
                page: (blocks.at(5) ?? 0).max(0),
                pages: (blocks.at(6) ?? 0).max(0),
                place: place.clamp(0.0, 1.0),
                at: today,
                last_read: .some(now),
            ),
        )
    }
}

fn my_text_size(lib: Library, who: Actor) -> Float {
    lib.reader_text_size.get(who.id()) ?? lib.text_size
}

fn my_line_spacing(lib: Library, who: Actor) -> Float {
    lib.reader_line_spacing.get(who.id()) ?? lib.line_spacing
}

fn my_face(lib: Library, who: Actor) -> Text {
    lib.reader_face.get(who.id()) ?? lib.face
}

fn my_justified(lib: Library, who: Actor) -> Bool {
    lib.reader_justified.get(who.id()) ?? lib.justified
}

fn my_animate_turns(lib: Library, who: Actor) -> Bool {
    lib.reader_animate_turns.get(who.id()) ?? lib.animate_turns
}

fn my_auto_hide(lib: Library, who: Actor) -> Bool {
    lib.reader_auto_hide.get(who.id()) ?? lib.auto_hide
}

fn my_margin(lib: Library, who: Actor) -> Text {
    lib.reader_margin.get(who.id()) ?? lib.margin
}

fn my_reading_mode(lib: Library, who: Actor) -> Text {
    lib.reader_reading_mode.get(who.id()) ?? lib.reading_mode
}

fn my_scheme(lib: Library, who: Actor) -> Text {
    lib.reader_scheme.get(who.id()) ?? lib.scheme
}

fn my_sort_by(lib: Library, who: Actor) -> Text {
    lib.reader_sort_by.get(who.id()) ?? lib.sort_by
}

fn my_hide_finished(lib: Library, who: Actor) -> Bool {
    lib.reader_hide_finished.get(who.id()) ?? lib.hide_finished
}

action reset_reading(lib: Library) (did: "reset reading settings") {
    let reader = invoker.id()
    lib.reader_text_size.remove(reader)
    lib.reader_line_spacing.remove(reader)
    lib.reader_face.remove(reader)
    lib.reader_justified.remove(reader)
    lib.reader_animate_turns.remove(reader)
    lib.reader_auto_hide.remove(reader)
    lib.reader_margin.remove(reader)
    lib.reader_reading_mode.remove(reader)
    lib.reader_scheme.remove(reader)
    for f in lib.fonts {
        if f.reader_size.get(reader) != .none { f.reader_size.remove(reader) }
        if f.reader_shown.get(reader) != .none { f.reader_shown.remove(reader) }
    }
}

/// Sets the page's text size, within what a page can be read at.
action set_text_size(lib: Library, size: Float) (did: "changed the text size") {
    lib.reader_text_size.put(invoker.id(), size.clamp(0.8, 2.0))
}

/// Sets the page's line spacing.
action set_line_spacing(lib: Library, spacing: Float) (did: "changed the line spacing") {
    lib.reader_line_spacing.put(invoker.id(), spacing.clamp(0.95, 1.6))
}

/// Sets the face the page is set in.
action set_face(lib: Library, face: Text) (did: "chose the reading face") {
    lib.reader_face.put(invoker.id(), face)
}

/// Adds the family `family`, which this device has, to the reader's faces.
action add_font(lib: Library, family: Text) (icon: .plus, did: "added a reading face") {
    require family.trim() != "" "A face has a family"
    let face = family.trim()
    if lib.fonts.any(f -> f.family == face) {
        return
    }
    lib.fonts.insert(Font(family: face, size: 1.0))
}

/// Gives the face `f` the name a person reads it by; empty calls it what its family is.
action rename_font(lib: Library, f: Font, name: Text) (did: "renamed a reading face") {
    f.name = name.trim()
}

/// Sets how large the face `f` reads beside the others.
action set_font_size(lib: Library, f: Font, size: Float) (did: "changed a reading face's size") {
    f.reader_size.put(invoker.id(), size.clamp(0.7, 1.4))
}

/// Says whether the face `f` appears in the reader's picker.
action set_font_shown(lib: Library, f: Font, shown: Bool) (did: "changed whether a face shows") {
    f.reader_shown.put(invoker.id(), shown)
}

/// Takes a face of the person's own out of the reader's picker.
destructive action remove_font(lib: Library, f: Font) (did: "removed a reading face") {
    require not f.builtin "The reader's own faces stay"
    // What the face is called is read before it goes: once it is away, nothing of it is left.
    let family = f.family
    lib.fonts.remove(f)
    if lib.face == family {
        lib.face = "serif"
    }
    for reader in lib.reader_face.keys() {
        if lib.reader_face.get(reader) == .some(family) { lib.reader_face.remove(reader) }
    }
}

/// What a face is called where a person reads it: the name someone gave it, else what its
/// family is.
fn font_title(f: Font) -> Text {
    if f.name.trim() != "" { f.name.trim() } else { font_family_title(f.family) }
}

/// The name a family is known by where a person reads it.
fn font_family_title(family: Text) -> Text {
    if family == "serif" {
        "Serif"
    } else if family == "sans" {
        "Sans"
    } else if family == "mono" {
        "Monospace"
    } else if family == "libertinus" {
        "Libertinus"
    } else if family == "literata" {
        "Literata"
    } else if family == "garamond" {
        "EB Garamond"
    } else if family == "source_serif" { "Source Serif" } else { family }
}

/// The faces the reader's picker offers: the ones a person left shown.
fn shown_fonts(lib: Library, who: Actor) -> List<Font> {
    lib.fonts.filter(f -> f.reader_shown.get(who.id()) ?? f.shown).sort_by(.family)
}

/// The size the face `family` reads at, one for a family nobody tuned.
fn face_size(lib: Library, family: Text, who: Actor) -> Float {
    match lib.fonts.find(f -> f.family == family) {
        .some(f) => f.reader_size.get(who.id()) ?? f.size,
        .none => 1.0,
    }
}

/// How large the page is set: the text size, times the face's own.
fn reading_scale(lib: Library, who: Actor) -> Float {
    (my_text_size(lib, who) * face_size(lib, my_face(lib, who), who)).clamp(0.8, 2.0)
}

/// Whether the page's paragraphs are justified.
action set_justified(lib: Library, on: Bool) (did: "changed the paragraph fitting") {
    lib.reader_justified.put(invoker.id(), on)
}

action animate_pages(lib: Library, on: Bool) (did: "changed page turn animation") {
    lib.reader_animate_turns.put(invoker.id(), on)
}

action hide_controls(lib: Library, on: Bool) (did: "changed how reading controls hide") {
    lib.reader_auto_hide.put(invoker.id(), on)
}

/// Sets the page margin width: `narrow`, `medium`, or `wide`.
action set_margin(lib: Library, margin: Text) (did: "changed the page margins") {
    require margin == "narrow" or margin == "medium" or margin == "wide" "Margins are narrow, medium or wide"
    lib.reader_margin.put(invoker.id(), margin)
}

/// Sets the page margin width by segmented index (0 = narrow, 1 = medium, 2 = wide).
action set_margin_index(lib: Library, index: Int) (did: "changed the page margins") {
    set_margin(lib, margin_for(index))
}

/// Sets the reading layout: `paged` (one page), `two_up` (two columns), or `continuous` (scrolled).
action set_reading_mode(lib: Library, mode: Text) (did: "changed the reading layout") {
    require mode == "paged" or mode == "two_up" or mode == "continuous" "Reading layout is paged, two_up or continuous"
    lib.reader_reading_mode.put(invoker.id(), mode)
}

/// Sets the reading layout by segmented index (0 = paged, 1 = two_up, 2 = continuous).
action set_reading_mode_index(lib: Library, index: Int) (did: "changed the reading layout") {
    set_reading_mode(lib, mode_for(index))
}

/// Orders the shelf by title, by author, by last read, or by the books added last.
action set_shelf_sort(lib: Library, order: Text) (did: "sorted the shelf") {
    require order == "title" or order == "author" or order == "added" or order == "recent" "A shelf is sorted by title, author, recent or added"
    lib.reader_sort_by.put(invoker.id(), order)
}

/// Switch between a list and covers while keeping your preferred cover size.
action set_shelf_listed(lib: Library, listed: Bool) (
    label: "Change shelf layout",
    icon: .list,
    did: "changed the shelf layout",
) {
    lib.reader_listed.put(invoker.id(), listed)
}

/// Choosing a cover size also brings the covers back into view.
action set_cover_size(lib: Library, large: Bool) (
    label: "Choose cover size",
    icon: .layout_grid,
    did: "changed the cover size",
) {
    lib.reader_large_covers.put(invoker.id(), large)
    set_shelf_listed(lib, false)
}

/// Leaves the books a person finished off the shelf, or shows them again.
action set_hide_finished(lib: Library, hidden: Bool) (did: "changed whether finished books show") {
    lib.reader_hide_finished.put(invoker.id(), hidden)
}

/// Use the date for positions saved before the library tracked the time of day.
fn when_read(b: Book, who: Actor) -> Text {
    match my_progress(b, who) {
        .some(p) => match p.last_read {
            .some(t) => t.iso(),
            .none => p.at.iso(),
        },
        .none => "",
    }
}

fn when_added(b: Book) -> Text {
    match b.imported_at {
        .some(t) => t.iso(),
        .none => b.added.iso(),
    }
}

fn resume_location(b: Book, who: Actor) -> List<Int> {
    match my_progress(b, who) {
        .some(p) => if p.character >= 0 { [p.block, p.character] } else { [] },
        .none => [],
    }
}

/// The books the shelf shows `who`: the order it is sorted in, without the books they finished
/// when it hides those.
fn shelf(lib: Library, who: Actor, scope: Text) -> List<Book> {
    // A collection is shared. Its contents stay the same for every member.
    let collection = lib.collections.any(g -> g.id == scope)
    let order = my_sort_by(lib, who)
    let hide = my_hide_finished(lib, who)
    let shown = if collection {
        lib.books.filter(b -> b.groups.any(id -> id == scope))
    } else if scope == "archive" {
        lib.books.filter(b -> archived(b, who))
    } else {
        let active = lib.books.filter(b -> not archived(b, who))
        if scope == "unread" {
            active.filter(b -> my_progress(b, who) == .none)
        } else if scope == "reading" {
            active.filter(b -> in_progress(b, who))
        } else if scope == "favorites" {
            active.filter(b -> b.favorites.any(w -> w == who))
        } else if scope == "finished" {
            active.filter(b -> finished_by(b, who))
        } else if hide {
            active.filter(b -> not finished_by(b, who))
        } else { active }
    }
    if order == "author" {
        shown.sort_by(.author)
    } else if order == "added" {
        shown.sort_by(b -> when_added(b), desc)
    } else if order == "recent" {
        shown.sort_by(b -> when_read(b, who), desc)
    } else { shown.sort_by(.title) }
}

fn in_progress(b: Book, who: Actor) -> Bool {
    match my_progress(b, who) {
        .some(held) => not held.finished,
        .none => false,
    }
}

/// Whether the person reading `b` finished it.
fn finished_by(b: Book, who: Actor) -> Bool {
    match my_progress(b, who) {
        .some(held) => held.finished,
        .none => false,
    }
}

/// Marks `b` finished for the person reading it, or starts it again.
action set_finished(b: Book, finished: Bool = true) uses time (
    icon: .circle_check,
    did: "changed whether a book is finished",
) {
    if let held = b.progress.find(p -> p.who == invoker) {
        held.finished = finished
        held.at = today
    } else {
        b.progress.insert(
            Progress(
                who: invoker,
                chapter: 0,
                block: 0,
                page: 0,
                place: 0.0,
                finished: finished,
                at: today,
            ),
        )
    }
}

// The shelf, book menu and last page all toggle this reader's current
// record, including when a second press follows the first immediately.
action toggle_finished(b: Book) uses time (
    icon: .circle_check,
    did: "changed whether a book is finished",
) {
    set_finished(b, not finished_by(b, invoker))
}

/// Clear only this reader’s place. Bookmarks, notes and highlights stay in the book.
action mark_unread(b: Book) (did: "marked a book unread") {
    if let held = my_progress(b, invoker) { b.progress.remove(held) }
}

/// Steps to the next palette the reader ships with: its bar's quick switch.
action cycle_scheme(lib: Library) (icon: .palette, did: "changed the page palette") {
    let current = my_scheme(lib, invoker)
    let next = if current == "Paper" or current == "Light" {
        "Sepia"
    } else if current == "Sepia" {
        "Slate"
    } else if current == "Slate" {
        "Night"
    } else if current == "Night" or current == "Dark" { "High contrast" } else { "Paper" }
    set_scheme(lib, next)
}

/// The palette the page is set in, by name.
action set_scheme(lib: Library, name: Text) (did: "chose the page palette") {
    lib.reader_scheme.put(invoker.id(), name)
}

// Resolve the index against the names the person saw, even when a collaborator
// has just added a palette ahead of it.
action choose_scheme(lib: Library, names: List<Text>, index: Int) (did: "chose the page palette") {
    if let name = names.at(index) {
        if lib.schemes.any(s -> s.name == name) { set_scheme(lib, name) }
    }
}

fn palette_taken(lib: Library, name: Text) -> Bool {
    let key = name.trim().lower()
    key == "light" or key == "dark" or lib.schemes.any(s -> s.name.lower() == key)
}

action create_palette(lib: Library, name: Text, paper: Text, ink: Text) (did: "created a palette") {
    add_scheme(lib, name, paper, ink)
    set_scheme(lib, name.trim())
}

/// A palette of the person's own, from a paper and an ink colour.
action add_scheme(lib: Library, name: Text, page: Text, ink: Text) (did: "made a page palette") {
    require name.trim() != "" "A palette is made under a name"
    require not palette_taken(lib, name) "This palette name is already in use"
    require page.lower() != ink.lower() "Choose different paper and ink colours"
    lib.schemes.insert(
        Scheme(name: name.trim(), page: page, ink: ink, accent: "#3a7bd5", builtin: false),
    )
}

/// Deletes a palette of the person's own. The four the reader ships with stay.
destructive action delete_scheme(lib: Library, scheme: Scheme) (did: "deleted a page palette") {
    require not scheme.builtin "The reader's own palettes stay"
    // The palette's name is read before it goes: once it is away, nothing of it is left.
    let name = scheme.name
    lib.schemes.remove(scheme)
    if lib.scheme == name {
        lib.scheme = "Sepia"
    }
    for reader in lib.reader_scheme.keys() {
        if lib.reader_scheme.get(reader) == .some(name) { lib.reader_scheme.remove(reader) }
    }
}

/// The palette `lib` reads in: the one chosen, or the sepia page where it names none.
fn scheme_of(lib: Library, who: Actor) -> Option<Scheme> {
    let chosen = my_scheme(lib, who)
    let wanted = if chosen == "Light" {
        "Paper"
    } else if chosen == "Dark" { "Night" } else { chosen }
    lib.schemes.find(s -> s.name == wanted) ?? lib.schemes.find(s -> s.name == "Sepia")
}

/// The paper of the page the library reads in.
fn paper_of(lib: Library, who: Actor) -> Text {
    match scheme_of(lib, who) {
        .some(scheme) => scheme.page,
        .none => "#f5ead6",
    }
}

/// The ink of the page the library reads in.
fn ink_of(lib: Library, who: Actor) -> Text {
    match scheme_of(lib, who) {
        .some(scheme) => scheme.ink,
        .none => "#33291d",
    }
}

/// The words a passage of `b` holds, at `chapter`, block `block`, characters `start`..`end`.
fn passage_of(b: Book, chapter: Int, block: Int, start: Int, end: Int) -> Text {
    let body = match b.chapters.at(chapter) {
        .some(found) => found.body,
        .none => RichText(""),
    }
    let line = body.text.split("\n").at(block) ?? ""
    line.slice(start, end)
}

/// The lines the chapter at `chapter` is set in: its blocks, one a line.
fn chapter_lines(b: Book, chapter: Int) -> List<Text> {
    match b.chapters.at(chapter) {
        .some(c) => c.body.text.split("\n"),
        .none => [],
    }
}

/// Count occurrences in reading order without keeping every range for a common letter.
action count_matches(chapters: List<Chapter>, words: Text) -> List<Int> (
    icon: .search,
    label: "Count matches",
) {
    let query = words.trim()
    if query == "" {
        []
    } else {
        chapters.map(c -> c.body.match_ranges(query).len())
    }
}

// Begin at the reading position, including a match that overlaps it.
// Refinements reuse the same position even if a shorter query jumped ahead.
fn first_hit(
    chapters: List<Chapter>,
    words: Text,
    counts: List<Int>,
    section: Int,
    block: Int,
    character: Int,
) -> Int {
    let index = counts.take(section).sum()
    if (counts.at(section) ?? 0) > 0 and (block > 0 or character > 0) {
        if let c = chapters.at(section) {
            for span in chapter_matches(c, words) {
                let paragraph = span.at(0) ?? 0
                if paragraph > block or paragraph == block and (span.at(2) ?? 0) > character {
                    return index
                }
                index = index + 1
            }
        }
    }
    if index < counts.sum() { index } else { 0 }
}

// The reading surface takes block, start and end. Keep the chapter beside them so
// paging away cannot highlight unrelated text at the same offset.
fn match_at(chapters: List<Chapter>, words: Text, counts: List<Int>, hit: Int) -> List<Int> {
    let section = 0
    let local = hit
    for count in counts {
        if local < count {
            if let c = chapters.at(section), span = chapter_matches(c, words).at(local) {
                return [span.at(0) ?? 0, span.at(1) ?? 0, span.at(2) ?? 0, section]
            }
            return []
        }
        local = local - count
        section = section + 1
    }
    []
}

fn chapter_matches(c: Chapter, words: Text) -> List<List<Int>> {
    let query = words.trim()
    if query == "" { [] } else { c.body.match_ranges(query) }
}

fn passage_bands(marks: List<Mark>) -> List<Text> {
    marks.filter(m -> m.kind == "highlight" or m.kind == "note").flat_map(m -> bands_of(m))
}

/// How far through the matching words the reader is.
fn matches_said(hit: Int, count: Int) -> Text {
    if count == 0 {
        "No matches"
    } else if count == 1 { "1 match" } else { "Match {hit + 1} of {count}" }
}

/// The ranges a passage covers, each `block, start, end` in threes, as a selection answers them.
fn pieces_of(ranges: List<Int>) -> List<Int> {
    pieces_from(ranges, 0)
}

/// [`pieces_of`] from the range at `at`, keeping the threes a selection gives.
fn pieces_from(ranges: List<Int>, at: Int) -> List<Int> {
    if let block = ranges.at(at), start = ranges.at(at + 1), end = ranges.at(at + 2) {
        [[block, start, end], pieces_from(ranges, at + 3)].flat_map(x -> x)
    } else { [] }
}

/// The bands a mark's ranges draw, each `block:start:end:colour`.
fn bands_of(m: Mark) -> List<Text> {
    bands_from(m.pieces, 0, m.color)
}

/// [`bands_of`] from the range at `at`.
fn bands_from(pieces: List<Int>, at: Int, color: Text) -> List<Text> {
    if let block = pieces.at(at), start = pieces.at(at + 1), end = pieces.at(at + 2) {
        [["{block}:{start}:{end}:{color}"], bands_from(pieces, at + 3, color)].flat_map(x -> x)
    } else { [] }
}

/// The words a passage's ranges hold, each block's words in order, the blocks apart.
fn passage_words(b: Book, chapter: Int, ranges: List<Int>) -> Text {
    words_from(b, chapter, ranges, 0).join(" … ")
}

/// [`passage_words`] from the range at `at`, keeping only the blocks that say something.
fn words_from(b: Book, chapter: Int, ranges: List<Int>, at: Int) -> List<Text> {
    if let block = ranges.at(at), start = ranges.at(at + 1), end = ranges.at(at + 2) {
        let said = passage_of(b, chapter, block, start, end)
        [[said], words_from(b, chapter, ranges, at + 3)]
            .flat_map(x -> x)
            .filter(words -> words != "")
    } else { [] }
}

/// Highlights the passage of `b`'s open chapter: its ranges, each `block, start, end`.
action highlight(b: Book, chapter: Int, ranges: List<Int>, color: Text) uses time (
    did: "highlighted a passage",
) {
    let pieces = pieces_of(ranges)
    b.marks.insert(
        Mark(
            kind: "highlight",
            chapter: chapter,
            block: ranges.at(0) ?? 0,
            start: ranges.at(1) ?? 0,
            end: ranges.at(2) ?? 0,
            excerpt: passage_words(b, chapter, ranges),
            color: color,
            created: today,
            book: .some(b),
            pieces: pieces,
        ),
    )
}

/// Writes a note on the passage of `b`'s open chapter.
action add_note(b: Book, chapter: Int, ranges: List<Int>, color: Text, text: RichText) uses time (
    did: "wrote a note on a passage",
) {
    require text.text.trim() != "" "Write a note first"
    let pieces = pieces_of(ranges)
    b.marks.insert(
        Mark(
            kind: "note",
            chapter: chapter,
            block: ranges.at(0) ?? 0,
            start: ranges.at(1) ?? 0,
            end: ranges.at(2) ?? 0,
            excerpt: passage_words(b, chapter, ranges),
            color: color,
            text: text,
            created: today,
            book: .some(b),
            pieces: pieces,
        ),
    )
}

fn bookmark_at(b: Book, chapter: Int, block: Int, character: Int) -> Option<Mark> {
    b.marks.find(
        m -> m.kind == "bookmark"
            and m.chapter == chapter
            and m.block == block
            and m.start == character,
    )
}

/// Adds or removes a bookmark at a particular word in the chapter.
action toggle_bookmark(b: Book, chapter: Int, block: Int, character: Int = 0) uses time (
    did: "bookmarked a page, or took its bookmark off",
) {
    let start = character.max(0)
    if let held = bookmark_at(b, chapter, block, start) {
        b.marks.remove(held)
        return
    }
    let line = chapter_lines(b, chapter).at(block) ?? ""
    let excerpt = if start < line.len() {
        passage_preview(line.slice(start, line.len()))
    } else { b.chapters.at(chapter)?.title ?? "" }
    b.marks.insert(
        Mark(
            kind: "bookmark",
            chapter: chapter,
            block: block,
            start: start,
            excerpt: excerpt,
            color: "#f5d76e",
            created: today,
            book: .some(b),
        ),
    )
}

fn on_passage(b: Book, m: Mark) -> Bool {
    (m.kind == "highlight" or m.kind == "note") and b.marks.any(x -> x == m)
}

/// Comments on a highlight or note in this book.
action comment(b: Book, m: Mark, text: RichText) uses time (did: "commented on a highlight") {
    require on_passage(b, m) "Choose a highlight or note in this book"
    require text.text.trim() != "" "Write a comment first"
    b.marks.insert(
        Mark(
            kind: "comment",
            chapter: m.chapter,
            block: m.block,
            start: m.start,
            end: m.end,
            excerpt: m.excerpt,
            color: m.color,
            text: text,
            created: today,
            on: m.id,
            book: .some(b),
            pieces: m.pieces,
        ),
    )
}

/// Recolours a highlight, and the notes on it.
action change_color(b: Book, m: Mark, color: Text) (did: "recoloured a highlight") {
    require on_passage(b, m) "Choose a highlight or note in this book"
    m.color = color
    for note in b.marks.filter(x -> x.on == m.id) {
        note.color = color
    }
}

/// Applies the highlighter chosen from the palette to this passage and its comments.
action choose_highlighter(b: Book, m: Mark, index: Int) (did: "recoloured a highlight") {
    require index >= 0 and index < highlight_colours().len() "Choose a highlighter"
    change_color(b, m, highlighter_at(index))
}

fn revision_of(words: RichText) -> Text {
    words.markdown(links: Map<Text>(), from: "")
}

/// Adds a note to an existing highlight or edits the author's note or comment.
action edit_mark_text(b: Book, m: Mark, text: RichText, original: Option<Text> = .none) (
    icon: .pencil,
    label: "Edit annotation",
) {
    require b.marks.any(x -> x == m) and m.kind != "bookmark" "Choose a highlight, note or comment in this book"
    require created(m)?.owner == invoker "Only the author can edit this annotation"
    require text.text.trim() != "" "Write something first"
    require original == .none or original == .some(revision_of(m.text)) "This annotation has changed. Check the latest version before saving."
    if m.kind == "highlight" {
        m.kind = "note"
    }
    m.text = text
}

/// Copies a passage, so it can be pasted anywhere: what a selection's Copy does.
action copy_passage(text: Text) uses clipboard (icon: .copy, label: "Copy the passage") {
    if text.trim() != "" { clipboard.copy(text) }
}

/// Deletes a mark, and the comments on it.
destructive action delete_mark(b: Book, m: Mark) (did: "deleted a mark") {
    require b.marks.any(x -> x == m) "Choose an annotation in this book"
    for note in b.marks.filter(x -> x.on == m.id) {
        b.marks.remove(note)
    }
    b.marks.remove(m)
}

/// The text a field of a JSON object holds, or empty where it holds none.
fn text_in(fields: Map<json.Value>, name: Text) -> Text {
    match fields.get(name) {
        .some(value) => match value {
            .string(text) => text,
            .object(inner) => "",
            .array(items) => "",
            .number(number) => "",
            .bool(flag) => "",
            .null => "",
        },
        .none => "",
    }
}

/// The texts an array of a JSON object holds, or none.
fn strings_in(fields: Map<json.Value>, name: Text) -> List<Text> {
    match fields.get(name) {
        .some(value) => match value {
            .array(items) => items
                .map(
                    item -> match item {
                        .string(text) => text,
                        .object(inner) => "",
                        .array(inside) => "",
                        .number(number) => "",
                        .bool(flag) => "",
                        .null => "",
                    },
                )
                .filter(text -> text != ""),
            .object(inner) => [],
            .string(text) => [],
            .number(number) => [],
            .bool(flag) => [],
            .null => [],
        },
        .none => [],
    }
}

/// The value a key holds inside each object of a JSON array's objects, as `name` reads an
/// author's name.
fn names_in(fields: Map<json.Value>, list: Text, key: Text) -> List<Text> {
    match fields.get(list) {
        .some(value) => match value {
            .array(items) => items
                .map(
                    item -> match item {
                        .object(one) => text_in(one, key),
                        .string(text) => "",
                        .array(inside) => "",
                        .number(number) => "",
                        .bool(flag) => "",
                        .null => "",
                    },
                )
                .filter(text -> text != ""),
            .object(inner) => [],
            .string(text) => [],
            .number(number) => [],
            .bool(flag) => [],
            .null => [],
        },
        .none => [],
    }
}

// Only use catalogue links to Gutenberg, including artwork a window loads on display.
fn format_in(fields: Map<json.Value>, media: Text) -> Text {
    let url = match fields.get("formats") {
        .some(value) => match value {
            .object(formats) => text_in(formats, media).trim(),
            .string(text) => "",
            .array(items) => "",
            .number(number) => "",
            .bool(flag) => "",
            .null => "",
        },
        .none => "",
    }
    if url.starts_with("https://www.gutenberg.org/") or url.starts_with("https://gutenberg.org/") {
        url
    } else { "" }
}

// A valid empty result and an unreadable reply have different consequences for the shelf.
fn catalogue_results(body: Text) -> Option<List<json.Value>> {
    match json.parse(body) {
        .err(why) => .none,
        .ok(document) => match document {
            .object(fields) => match fields.get("results") {
                .some(value) => match value {
                    .array(items) => .some(items),
                    .object(object) => .none,
                    .string(text) => .none,
                    .number(number) => .none,
                    .bool(flag) => .none,
                    .null => .none,
                },
                .none => .none,
            },
            .array(items) => .none,
            .string(text) => .none,
            .number(number) => .none,
            .bool(flag) => .none,
            .null => .none,
        },
    }
}

/// Searches Project Gutenberg for downloadable EPUBs.
action find_books(lib: Library, query: Text) uses web (
    icon: .search,
    did: "searched for books",
    search: Found,
) {
    let words = query.trim()
    if words == "" {
        return
    }
    let answer = web.get("https://gutendex.com/books/?search={words.url_encode()}")
    let results = if answer.ok { catalogue_results(answer.text()) } else { .none }
    if let books = results {
        // The system search reads this answer from the newly published resources.
        clear_found(lib)
        lib.online_query = words
        for book in books {
            match book {
                .object(fields) => {
                    let url = format_in(fields, "application/epub+zip")
                    let title = text_in(fields, "title").trim()
                    if url != "" and title != "" and not lib.found.any(f -> f.url == url) {
                        lib.found.insert(
                            Found(
                                title: title,
                                author: names_in(fields, "authors", "name").join(", "),
                                url: url,
                                cover: format_in(fields, "image/jpeg"),
                                language: strings_in(fields, "languages").first() ?? "",
                                query: words,
                                summary: strings_in(fields, "summaries").first() ?? "",
                                subjects: strings_in(fields, "subjects").join(" · "),
                            ),
                        )
                    }
                }
                .string(text) => {}
                .array(items) => {}
                .number(number) => {}
                .bool(flag) => {}
                .null => {}
            }
        }
    } else {
        lib.failed_query = words
    }
}

// A file can have more than one catalogue address. Keep the addresses on the
// book so removing it makes the result downloadable again.
fn catalogue_books(lib: Library) -> List<Book> {
    lib.books.filter(b -> not b.catalogue_urls.is_empty())
}

fn catalogue_copy(downloads: List<Book>, f: Found) -> Option<Book> {
    downloads.find(b -> b.catalogue_urls.any(url -> url == f.url))
}

/// Downloads the book an online search found and opens it: the window opens the book the
/// action returns, as it opens what any primary action makes. An answer that did not come
/// leaves the book found, so the person can ask again.
action download_found(lib: Library, f: Found) -> Option<Book> uses web (
    icon: .cloud_download,
    did: "downloaded a book",
) {
    if let held = catalogue_copy(catalogue_books(lib), f) {
        return .some(held)
    }
    let answer = web.get(f.url)
    if not answer.ok {
        f.download_failed = true
        return .none
    }
    let file = File.of_bytes("{f.title}.epub", answer.body)
    let book = open_book(lib, file)
    book.catalogue_urls.add(f.url)
    f.download_failed = false
    return .some(book)
}

/// Takes an online search's answers away.
action clear_found(lib: Library) (did: "cleared the books found online") {
    lib.online_query = ""
    lib.failed_query = ""
    for old in lib.found {
        lib.found.remove(old)
    }
}

/// Keep the author's name and the current chapter together so a long chapter
/// label never squeezes the title out of a narrow row.
fn reading_line(b: Book, progress: Option<Progress>) -> Text {
    let author = author_of(b)
    if let p = progress {
        let chapter = b.chapters.at(p.chapter)?.title ?? ""
        let location = if chapter == "" { progress_of(b, progress, false) } else { chapter }
        if not p.finished and location != "" { "{author} · {location}" } else { author }
    } else { author }
}

/// A row has room for a percentage beside the title. A card has a full line
/// for the chapter count and shows the fraction on its cover.
fn progress_of(b: Book, progress: Option<Progress>, compact: Bool) -> Text {
    match progress {
        .none => "Unread",
        .some(p) => if p.finished {
            "Finished"
        } else if compact {
            let share = book_progress(b, p.chapter, saved_fraction(p))
            "{(share * 100.0).to_int().min(99)}%"
        } else {
            let total = b.chapters.len()
            let ch = (p.chapter + 1).clamp(1, total.max(1))
            if total == 0 { "" } else { "Chapter {ch} of {total}" }
        },
    }
}

/// A title leaf contributes only its own text. Use equal weights until an
/// older import has had its first measurement.
fn book_progress(b: Book, chapter: Int, within: Float) -> Float {
    let lengths = b.lengths
    let count = b.chapters.len().max(1)
    let weight = lengths.at(chapter) ?? 1
    let share = if lengths.len() == count {
        (lengths.take(chapter).sum().to_float() + weight.to_float() * within) / lengths.sum().max(1).to_float()
    } else {
        (chapter.to_float() + within) / count.to_float()
    }
    share.clamp(0.0, 1.0)
}

fn saved_fraction(p: Progress) -> Float {
    if p.within >= 0.0 {
        p.within
    } else if p.pages > 0 { p.page.to_float() / p.pages.to_float() } else { p.place }
}

fn shelf_progress(b: Book, who: Actor) -> Option<Float> {
    match my_progress(b, who) {
        .none => .none,
        .some(p) => if p.finished {
            .some(1.0)
        } else {
            .some(book_progress(b, p.chapter, saved_fraction(p)))
        },
    }
}

/// Index of the margin choice for segmented controls: 0 = narrow, 1 = medium, 2 = wide.
fn margin_index(margin: Text) -> Int {
    if margin == "narrow" { 0 } else if margin == "wide" { 2 } else { 1 }
}

/// Margin name for a segmented control index.
fn margin_for(index: Int) -> Text {
    if index == 0 { "narrow" } else if index == 2 { "wide" } else { "medium" }
}

/// Index of the reading layout for segmented controls: 0 = paged, 1 = two_up, 2 = continuous.
fn mode_index(mode: Text) -> Int {
    if mode == "two_up" { 1 } else if mode == "continuous" { 2 } else { 0 }
}

/// Reading layout name for a segmented control index.
fn mode_for(index: Int) -> Text {
    if index == 1 { "two_up" } else if index == 2 { "continuous" } else { "paged" }
}

/// Who wrote a book, as its card says it.
fn author_of(b: Book) -> Text {
    display_author(b.author)
}

fn display_author(author: Text) -> Text {
    if author == "" { "Unknown author" } else { author }
}

/// The highlighters in reading order. The shared picker speaks their colour names.
fn highlight_colours() -> List<Text> {
    ["#f5d76e", "#b7e1a1", "#f5b7d0", "#a9cdf5", "#d4b7f5"]
}

fn highlighter_at(i: Int) -> Text {
    highlight_colours().at(i) ?? "#f5d76e"
}

/// Keep the selection actions close even when the passage spans several pages.
fn passage_preview(words: Text) -> Text {
    if words.len() > 160 { "{words.slice(0, 160)}…" } else { words }
}

/// Keep a book's actions available while reading and on any shelf.
template view book_commands(
    b: Book,
    editing: State<Option<Book>>,
    original: State<List<Text>>,
    edit_title: State<Text>,
    edit_author: State<Text>,
    edit_subject: State<Text>,
    edit_language: State<Text>,
    filing: State<List<Text>>,
) {
    ui.MenuItem("Book details", icon: .pencil) {
        on choose: set(original, book_facts(b))
            .then(set(edit_title, b.title))
            .then(set(edit_author, b.author))
            .then(set(edit_subject, b.subject))
            .then(set(edit_language, b.language))
            .then(set(editing, b))
    }
    ui.MenuSeparator()
    ui.MenuItem("Favorite", icon: .star, checked: b.favorites.any(w -> w == invoker)) {
        on choose: toggle_favorite(b)
    }
    ui.MenuItem("Finished", icon: .circle_check, checked: finished_by(b, invoker)) {
        on choose: toggle_finished(b)
    }
    ui.MenuItem("Collections…", icon: .folder_open) {
        on choose: set(filing, [b.id])
    }
    let stored = archived(b, invoker)
    ui.MenuItem(
        if stored { "Return to my shelf" } else { "Move to my archive" },
        icon: if stored { .layers } else { .archive },
    ) {
        on choose: archive_books([b], not stored)
    }
}

/// The same commands are offered for a cover and for a compact library row.
template view shelf_commands(
    b: Book,
    group: Option<BookCollection>,
    editing: State<Option<Book>>,
    original: State<List<Text>>,
    edit_title: State<Text>,
    edit_author: State<Text>,
    edit_subject: State<Text>,
    edit_language: State<Text>,
    filing: State<List<Text>>,
) {
    ui.MenuItem("Read", icon: .book_open) {
        on choose: open(b)
    }
    book_commands(
        b,
        editing,
        original,
        edit_title,
        edit_author,
        edit_subject,
        edit_language,
        filing,
    )
    if my_progress(b, invoker) != .none {
        ui.MenuItem("Mark unread", icon: .book_open) {
            on choose: mark_unread(b)
        }
    }
    if let g = group {
        ui.MenuItem("Remove from collection", icon: .minus) {
            on choose: set_membership(b, g, false)
        }
    }
    ui.MenuSeparator()
    ui.MenuItem("Remove from shared library…", icon: .trash_2, destructive: true) {
        on choose: remove_book(b)
    }
}

template view collection_commands(
    g: BookCollection,
    renaming: State<Option<BookCollection>>,
    draft: State<Text>,
) {
    ui.MenuItem("Rename collection…", icon: .pencil) {
        on choose: set(draft, g.name).then(set(renaming, g))
    }
    ui.MenuItem("Delete collection…", icon: .trash_2, destructive: true) {
        on choose: delete_collection(g)
    }
}

/// A partial choice cycles through all, none and the original selection.
/// Closing the picker keeps the selection or passage the reader came from.
view collection_picker(lib: Library, books: List<Book>, filing: State<List<Text>>) {
    state creating: Bool = false
    state name: Text = ""
    state include: List<Text> = []
    state exclude: List<Text> = []
    let added = lib.collections.filter(g -> include.contains(g.id))
    let removed = lib.collections.filter(g -> exclude.contains(g.id))
    let taken = name_taken(lib, "", name)
    let changed = name.trim() != "" or not added.is_empty() or not removed.is_empty()
    ui.ModalDialog(
        title: "Collections",
        open: true,
        primary: "Save",
        primary_enabled: changed and not taken and not books.is_empty(),
        secondary: "Cancel",
    ) {
        stack(gap: .related) {
            if books.is_empty() {
                text("These books are no longer in the library", secondary: true)
            } else {
                if books.len() == 1 {
                    if let b = books.first() {
                        ui.ListRow(
                            title: b.title,
                            secondary: author_of(b),
                            picture: b.cover,
                            aspect: .portrait,
                        )
                    }
                } else {
                    text("{books.len()} selected", role: .heading)
                }
                if creating or lib.collections.is_empty() or name != "" {
                    ui.TextInput(bind: name, placeholder: "New collection", autofocus: true)
                } else {
                    ui.Button("New collection", icon: .folder_plus, role: .plain) {
                        on press: set(creating, true)
                    }
                }
                if taken {
                    text("A collection with this name already exists", role: .caption)
                }
                for g in lib.collections.sort_by(.name) {
                    let count = books.filter(b -> b.groups.any(id -> id == g.id)).len()
                    let some = count > 0 and count < books.len()
                    let adding = include.contains(g.id)
                    let removing = exclude.contains(g.id)
                    let mixed = some and not adding and not removing
                    let all = adding or not removing and count == books.len()
                    let total = if adding { books.len() } else if removing { 0 } else { count }
                    ui.ListRow(
                        title: g.name,
                        wrap_title: true,
                        icon: .folder,
                        secondary: if books.len() > 1 {
                            "{total} of {books.len()} selected books"
                        } else { "" },
                        choice: all,
                        mixed: mixed,
                    ) {
                        on activate: if adding and some {
                            set(include, toggle_pick(include, g.id))
                                .then(
                                    set(exclude, toggle_pick(exclude, g.id)),
                                )
                        } else if removing or all and not adding {
                            set(exclude, toggle_pick(exclude, g.id))
                        } else { set(include, toggle_pick(include, g.id)) }
                    }
                }
            }
        }
        on act_primary: organize_books(books, added, removed, name)
            .then(set(name, ""))
            .then(set(creating, false))
            .then(set(include, []))
            .then(set(exclude, []))
            .then(set(filing, []))
        on act_secondary: set(name, "")
            .then(set(creating, false))
            .then(set(include, []))
            .then(set(exclude, []))
            .then(set(filing, []))
        on dismiss: set(name, "")
            .then(set(creating, false))
            .then(set(include, []))
            .then(set(exclude, []))
            .then(set(filing, []))
    }
}

template view manage_books(
    books: List<Book>,
    chosen: List<Book>,
    group: Option<BookCollection>,
    listed: Bool,
    large_covers: Bool,
    choosing: Bool,
    members: List<Text>,
    initial: State<List<Text>>,
    picked: State<List<Text>>,
    showing: State<Int>,
    filing: State<List<Text>>,
) {
    let marked = if choosing { chosen.map(b -> b.id) } else { picked }
    let add = not choosing and chosen.any(b -> not b.favorites.any(w -> w == invoker))
    stack(fill, gap: .related, padding: .group) {
        if choosing {
            if let g = group {
                text(g.name, role: .heading)
            }
        }
        if listed {
            ui.VirtualList(name: "Books", fill) {
                for b in books {
                    ui.ListItem(value: b.id) {
                        ui.ListRow(
                            title: b.title,
                            secondary: author_of(b),
                            picture: b.cover,
                            aspect: .portrait,
                            choice: marked.contains(b.id),
                        ) {
                            on activate: set(picked, toggle_pick(marked, b.id))
                                .then(set(initial, members))
                        }
                    }
                }
            }
        } else {
            ui.MediaGrid(size: if large_covers { .regular } else { .small }, fill) {
                on select(items: List<Book>): set(picked, items.map(b -> b.id))
                    .then(set(initial, members))
                for b in books {
                    ui.MediaCard(
                        item: b,
                        title: b.title,
                        picture: b.cover,
                        meta: [author_of(b), progress_of(b, my_progress(b, invoker), false)],
                        mark: if b.favorites.any(w -> w == invoker) { .star },
                        mark_label: "Favorite",
                        progress: shelf_progress(b, invoker),
                        aspect: .portrait,
                        selected: marked.contains(b.id),
                    ) {
                        on activate: set(picked, toggle_pick(marked, b.id))
                            .then(set(initial, members))
                    }
                }
            }
        }
        row(align: .center, gap: .related) {
            spacer()
            if choosing {
                if let g = group {
                    let added = chosen.filter(b -> not members.contains(b.id))
                    let removed = books.filter(
                        b -> members.contains(b.id) and not marked.contains(b.id),
                    )
                    if added.is_empty() and removed.is_empty() {
                        ui.Button("Done", icon: .check, role: .primary) {
                            on press: set(showing, 0).then(set(picked, [])).then(set(initial, []))
                        }
                    } else {
                        ui.Button("Cancel", role: .plain) {
                            on press: set(showing, 0).then(set(picked, [])).then(set(initial, []))
                        }
                        ui.Button("Save", icon: .check, role: .primary, key: "Ctrl+S") {
                            on press: revise_collection(g, added, removed)
                                .then(set(showing, 0))
                                .then(set(picked, []))
                                .then(set(initial, []))
                        }
                    }
                }
            } else if chosen.is_empty() {
                text("Choose books to manage together", secondary: true)
            } else {
                ui.Button(
                    if add { "Add to favorites" } else { "Remove from favorites" },
                    icon: .star,
                    icon_only: space.width < 42.0,
                    toggled: not add,
                ) {
                    on press: favorite_books(chosen, add).then(set(showing, 0))
                }
                ui.Button("Add to collection", icon: .folder, icon_only: space.width < 42.0) {
                    on press: set(filing, chosen.map(b -> b.id))
                }
                ui.MenuButton("More actions", icon: .ellipsis, icon_only: true) {
                    ui.MenuItem("Mark finished", icon: .circle_check) {
                        on choose: finish_books(chosen).then(set(showing, 0))
                    }
                    ui.MenuItem("Mark unread", icon: .book_open) {
                        on choose: unread_books(chosen).then(set(showing, 0))
                    }
                    if let g = group {
                        ui.MenuItem("Remove from collection", icon: .minus) {
                            on choose: file_books(chosen, g, false).then(set(showing, 0))
                        }
                    }
                    if chosen.any(b -> not archived(b, invoker)) {
                        ui.MenuItem("Move to my archive", icon: .archive) {
                            on choose: archive_books(chosen, true).then(set(showing, 0))
                        }
                    }
                    if chosen.any(b -> archived(b, invoker)) {
                        ui.MenuItem("Return to my shelf", icon: .layers) {
                            on choose: archive_books(chosen, false).then(set(showing, 0))
                        }
                    }
                    ui.MenuSeparator()
                    ui.MenuItem(
                        "Remove from shared library…",
                        icon: .trash_2,
                        destructive: true,
                    ) {
                        on choose: remove_books(chosen).then(set(showing, 0))
                    }
                }
            }
            spacer()
        }
    }
}

view library(lib: Library) {
    state searched: Text = "" kept
    state showing: Int = 0
    state picked: List<Text> = []
    state initial: List<Text> = []
    state scope: Text = ""
    state renaming: Option<BookCollection> = .none
    state editing: Option<Book> = .none
    state original: List<Text> = []
    state edit_title: Text = ""
    state edit_author: Text = ""
    state edit_subject: Text = ""
    state edit_language: Text = ""
    state filing: List<Text> = []
    state draft: Text = ""
    on show(b: Book): open(b)
    on show(g: BookCollection): set(scope, g.id).then(set(showing, 0))
    let browsing = showing != 1 and showing != 2
    // A short shelf can show several complete rows, but only part of a cover.
    // Keep an explicit layout choice across resizes.
    let short = space.height < 30.0
    let narrow = space.width < 36.0
    let listed = browsing and (lib.reader_listed.get(invoker.id()) ?? short)
    let large_covers = lib.reader_large_covers.get(invoker.id()) ?? false
    let group = lib.collections.find(g -> g.id == scope)
    // A collection can disappear while another member is looking at it.
    let active_scope = if group != .none
        or scope == "favorites"
        or scope == "unread"
        or scope == "reading"
        or scope == "archive"
        or scope == "finished" {
        scope
    } else { "" }
    let heading = if active_scope == "favorites" {
        "Favorites"
    } else if active_scope == "unread" {
        "Unread"
    } else if active_scope == "reading" {
        "Reading"
    } else if active_scope == "archive" {
        "My archive"
    } else if active_scope == "finished" { "Finished" } else { "All books" }
    let choosing = showing == 3 and group != .none
    let available: List<Book> = if not browsing {
        []
    } else if choosing { lib.books.sort_by(.title) } else { shelf(lib, invoker, active_scope) }
    let filtering = browsing and not choosing and showing != 4 and searched != ""
    let books = if filtering { available.matching(searched) } else { available }
    let places = not lib.books.is_empty() or not lib.collections.is_empty()
    let destination = if active_scope == "" { "all" } else { active_scope }
    let target = group?.id ?? ""
    let selecting = showing == 4 and not books.is_empty() and scope == active_scope
    // Only the difference between the last gesture and its baseline is
    // ours. Keep following live membership for every untouched book.
    let members = if choosing {
        books.filter(b -> b.groups.any(id -> id == target)).map(b -> b.id)
    } else { [] }
    let chosen = if choosing {
        books.filter(
            b -> if initial.contains(b.id) == picked.contains(b.id) {
                members.contains(b.id)
            } else { picked.contains(b.id) },
        )
    } else if selecting { books.filter(b -> picked.contains(b.id)) } else { [] }
    let on_shelf = browsing and not choosing and not selecting
    let resume = if on_shelf
        and not filtering
        and not short
        and active_scope == ""
        and books.len() > 1 {
        if my_sort_by(lib, invoker) == "recent" {
            books.find(b -> in_progress(b, invoker))
        } else {
            books
                .filter(b -> in_progress(b, invoker))
                .sort_by(b -> when_read(b, invoker), desc)
                .first()
        }
    } else { .none }
    if not browsing {
        ui.NavShell(title: "Books", can_go_back: true) {
            on back: set(showing, 0)
            on drop(files: List<File>): import_books(lib, target, false, files)
            content: {
                if showing == 1 {
                    library_settings(lib)
                } else {
                    found_books(lib, lib.found)
                }
            }
        }
    } else {
        ui.NavShell(
            content_kind: .grid,
            title: if choosing {
                if chosen.is_empty() { "Choose books" } else { "{chosen.len()} selected" }
            } else if selecting {
                if chosen.is_empty() { "Select books" } else { "{chosen.len()} selected" }
            } else if group != .none or not places { "Books" } else { heading },
            count: if places and on_shelf { .some(books.len()) } else { .none },
            sidebar_title: "Library",
            sidebar_collapse: .drawer,
            content_key: "{showing}/{active_scope}/{listed}",
            can_go_back: not on_shelf,
        ) {
            on search(words: Text): set(searched, words.trim())
            on submit_search: if let result = if filtering { books.first() } else { .none } {
                open(result)
            } else { set(searched, searched) }
            on back: set(showing, 0)
                .then(set(picked, []))
                .then(set(initial, []))
                .then(set(filing, []))
            on drop(files: List<File>): import_books(lib, target, false, files)
            sidebar: {
                if places and (on_shelf or selecting and space.width >= 42.0) {
                    ui.NavList(selected: destination) {
                        on select(place): set(scope, if place == "all" { "" } else { place })
                            .then(set(showing, 0))
                        ui.NavItem("all", "All books", icon: .layers)
                        ui.NavItem("reading", "Reading", icon: .book_open)
                        ui.NavItem("unread", "Unread", icon: .bookmark)
                        ui.NavItem("favorites", "Favorites", icon: .star)
                        ui.NavItem("finished", "Finished", icon: .circle_check)
                        ui.NavItem("archive", "My archive", icon: .archive)
                        ui.NavSection(
                            "Collections",
                            add: new_collection(lib),
                            caption: if lib.collections.is_empty() {
                                .some("No collections yet")
                            } else { .none },
                        ) {
                            for g in lib.collections.sort_by(.name) {
                                ui.NavItem(g.id, g.name, icon: .folder, item: g) {
                                    menu: {
                                        collection_commands(g, renaming, draft)
                                    }
                                }
                            }
                        }
                    }
                }
            }
            actions: {
                if selecting or choosing {
                    ui.Button(
                        if chosen.len() == books.len() {
                            "Clear selection"
                        } else { "Select all" },
                        role: .plain,
                    ) {
                        on press: set(
                                picked,
                                if chosen.len() == books.len() { [] } else { books.map(b -> b.id) },
                            )
                            .then(set(initial, members))
                    }
                }
                if on_shelf {
                    if group != .none and not books.is_empty() {
                        ui.Button("Choose books", icon: .book_open, role: .plain, in_menu: narrow) {
                            on press: set(initial, []).then(set(picked, [])).then(set(showing, 3))
                        }
                    }
                    ui.Button(
                        if group != .none { "Import into collection" } else { "Add books" },
                        icon: if narrow { .plus } else { .file_plus },
                        icon_only: narrow,
                        role: .plain,
                    ) {
                        on press: file.choose(
                            import_books(lib, target, true),
                            accept: ["application/epub+zip", ".epub"],
                        )
                    }
                    ui.SearchButton()
                    if not lib.books.is_empty() {
                        ui.MenuButton(
                            "Sort and display",
                            icon: .arrow_down_wide_narrow,
                            icon_only: true,
                            role: .plain,
                        ) {
                            ui.MenuItem("By title", checked: my_sort_by(lib, invoker) == "title") {
                                on choose: set_shelf_sort(lib, "title")
                            }
                            ui.MenuItem(
                                "By author",
                                checked: my_sort_by(lib, invoker) == "author",
                            ) {
                                on choose: set_shelf_sort(lib, "author")
                            }
                            ui.MenuItem(
                                "Last read",
                                checked: my_sort_by(lib, invoker) == "recent",
                            ) {
                                on choose: set_shelf_sort(lib, "recent")
                            }
                            ui.MenuItem(
                                "Added last",
                                checked: my_sort_by(lib, invoker) == "added",
                            ) {
                                on choose: set_shelf_sort(lib, "added")
                            }
                            ui.MenuSeparator()
                            ui.MenuItem("List", icon: .list, checked: listed) {
                                on choose: set_shelf_listed(lib, true)
                            }
                            ui.MenuItem(
                                "Small covers",
                                icon: .layout_grid,
                                checked: not large_covers and not listed,
                            ) {
                                on choose: set_cover_size(lib, false)
                            }
                            ui.MenuItem(
                                "Large covers",
                                icon: .layout_grid,
                                checked: large_covers and not listed,
                            ) {
                                on choose: set_cover_size(lib, true)
                            }
                            if active_scope == "" {
                                ui.MenuSeparator()
                                ui.MenuItem(
                                    "Hide finished",
                                    checked: my_hide_finished(lib, invoker),
                                ) {
                                    on choose: set_hide_finished(
                                        lib,
                                        not my_hide_finished(lib, invoker),
                                    )
                                }
                            }
                        }
                    }
                }
                // On a phone the layout choices already live in Sort and display.
                if selecting or choosing or on_shelf and not narrow and not lib.books.is_empty() {
                    ui.Button(
                        if listed { "Show covers" } else { "Show list" },
                        icon: if listed { .layout_grid } else { .list },
                        icon_only: true,
                        role: .plain,
                    ) {
                        on press: set_shelf_listed(lib, not listed)
                    }
                }
                if on_shelf {
                    if not filtering and not books.is_empty() {
                        ui.Button("Select books", icon: .circle_check, in_menu: true) {
                            on press: set(picked, []).then(set(filing, [])).then(set(showing, 4))
                        }
                    }
                    ui.Button("Find books online", icon: .search, in_menu: true) {
                        on press: set(showing, 2)
                    }
                    ui.Button("Settings", icon: .settings, in_menu: true) {
                        on press: set(showing, 1)
                    }
                }
            }
            content: {
                if selecting or choosing {
                    manage_books(
                        books,
                        chosen,
                        group,
                        listed,
                        large_covers,
                        choosing,
                        members,
                        initial,
                        picked,
                        showing,
                        filing,
                    )
                } else if filtering and books.is_empty() {
                    ui.EmptyState(
                        "No matching books",
                        icon: .search,
                        message: "Try a different title or author.",
                    )
                } else if lib.books.is_empty() and group == .none {
                    ui.EmptyState(
                        "No books yet",
                        icon: .book_open,
                        message: "Choose an EPUB to start reading.",
                        action: "Add books",
                    ) {
                        on act: file.choose(
                            import_books(lib, target, true),
                            accept: ["application/epub+zip", ".epub"],
                        )
                    }
                } else if active_scope == "archive" and books.is_empty() {
                    ui.EmptyState(
                        "Your archive is empty",
                        icon: .archive,
                        message: "Move books here from their menu. Your place and notes stay with each book.",
                        action: "Show all books",
                    ) {
                        on act: set(scope, "")
                    }
                } else if active_scope == ""
                    and books.is_empty()
                    and not lib.books.any(b -> not archived(b, invoker)) {
                    ui.EmptyState(
                        "All your books are archived",
                        icon: .archive,
                        action: "Open my archive",
                    ) {
                        on act: set(scope, "archive")
                    }
                } else if books.is_empty() and group == .none {
                    ui.EmptyState(
                        if active_scope == "favorites" {
                            "No favorites yet"
                        } else if active_scope == "unread" {
                            "No unread books"
                        } else if active_scope == "reading" {
                            "No books in progress"
                        } else if active_scope == "finished" {
                            "No finished books yet"
                        } else { "Finished books are hidden" },
                        icon: if active_scope == "favorites" { .star } else { .book_open },
                        message: if active_scope == "favorites" {
                            .some("Choose Favorite from a book’s menu to keep it here.")
                        } else { .none },
                        action: "Show all books",
                    ) {
                        on act: if active_scope == "" {
                            set_hide_finished(lib, false)
                        } else { set(scope, "") }
                    }
                } else {
                    stack(fill, gap: .group, padding: .group) {
                        if let g = group {
                            row(align: .center, gap: .related) {
                                stack(fill) {
                                    text(g.name, role: .title)
                                }
                                ui.MenuButton(
                                    "Collection options",
                                    icon: .folder,
                                    icon_only: true,
                                    role: .plain,
                                ) {
                                    collection_commands(g, renaming, draft)
                                }
                            }
                        }
                        if let current = resume {
                            let share = shelf_progress(current, invoker) ?? 0.0
                            let pct = (share * 100.0).to_int().min(99)
                            stack(max: 36rem, gap: .tight) {
                                text("Continue reading", role: .heading)
                                ui.ListRow(
                                    item: current,
                                    title: current.title,
                                    secondary: reading_line(
                                        current,
                                        my_progress(current, invoker),
                                    ),
                                    picture: current.cover,
                                    mark: if current.favorites.any(w -> w == invoker) { .star },
                                    mark_label: "Favorite",
                                    aspect: .portrait,
                                    value: if pct > 0 { "{pct}%" } else { "" },
                                ) {
                                    on activate: open(current)
                                    trailing: {
                                        ui.MenuButton(
                                            "Book options",
                                            icon: .ellipsis,
                                            icon_only: true,
                                            role: .plain,
                                        ) {
                                            shelf_commands(
                                                current,
                                                group,
                                                editing,
                                                original,
                                                edit_title,
                                                edit_author,
                                                edit_subject,
                                                edit_language,
                                                filing,
                                            )
                                        }
                                    }
                                    below: {
                                        if pct > 0 {
                                            ui.ProgressBar(
                                                value: share,
                                                accessible_name: "Reading progress",
                                            )
                                        }
                                    }
                                }
                                ui.ContextMenu {
                                    shelf_commands(
                                        current,
                                        group,
                                        editing,
                                        original,
                                        edit_title,
                                        edit_author,
                                        edit_subject,
                                        edit_language,
                                        filing,
                                    )
                                }
                            }
                        }
                        if books.is_empty() and group != .none {
                            ui.EmptyState(
                                "This collection is empty",
                                icon: .folder,
                                action: if lib.books.is_empty() {
                                    "Import into collection"
                                } else { "Choose books" },
                                inline: true,
                            ) {
                                on act: if lib.books.is_empty() {
                                    file.choose(
                                        import_books(lib, target, true),
                                        accept: ["application/epub+zip", ".epub"],
                                    )
                                } else {
                                    set(initial, []).then(set(picked, [])).then(set(showing, 3))
                                }
                            }
                        } else if listed {
                            ui.VirtualList(name: "Books", open_on_press: true, fill) {
                                on activate(b: Book): open(b)
                                for b in books {
                                    ui.ListItem(item: b, actions: []) {
                                        shelf_row(b)
                                        menu: {
                                            shelf_commands(
                                                b,
                                                group,
                                                editing,
                                                original,
                                                edit_title,
                                                edit_author,
                                                edit_subject,
                                                edit_language,
                                                filing,
                                            )
                                        }
                                    }
                                }
                            }
                        } else {
                            ui.MediaGrid(size: if large_covers { .regular } else { .small }, fill) {
                                for b in books {
                                    ui.MediaCard(
                                        item: b,
                                        title: b.title,
                                        picture: b.cover,
                                        meta: [
                                            author_of(b),
                                            progress_of(b, my_progress(b, invoker), false),
                                        ],
                                        mark: if b.favorites.any(w -> w == invoker) { .star },
                                        mark_label: "Favorite",
                                        progress: shelf_progress(b, invoker),
                                        aspect: .portrait,
                                    ) {
                                        menu: {
                                            shelf_commands(
                                                b,
                                                group,
                                                editing,
                                                original,
                                                edit_title,
                                                edit_author,
                                                edit_subject,
                                                edit_language,
                                                filing,
                                            )
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    if not filing.is_empty() {
        let targets = lib.books.filter(b -> filing.contains(b.id))
        collection_picker(lib, targets, filing)
    }
    if let b = editing {
        book_details(b, editing, original, edit_title, edit_author, edit_subject, edit_language)
    }
    if let g = renaming {
        let taken = name_taken(lib, g.id, draft)
        ui.ModalDialog(
            title: "Rename collection",
            open: true,
            primary: "Rename",
            primary_enabled: draft.trim() != "" and draft.trim() != g.name and not taken,
            secondary: "Cancel",
        ) {
            body: {
                stack(gap: .related) {
                    ui.TextInput(bind: draft, placeholder: "Collection name", autofocus: true)
                    if taken {
                        text("A collection with this name already exists", role: .caption)
                    }
                }
            }
            on act_primary: rename_collection(g, draft)
                .then(set(renaming, .none))
                .then(set(draft, ""))
            on act_secondary: set(renaming, .none).then(set(draft, ""))
            on dismiss: set(renaming, .none).then(set(draft, ""))
        }
    }
}

/// How the page is set: its size, spacing, face, how it is shown, how its paragraphs fit, and
/// the palettes it can be set in.
view library_settings(lib: Library) {
    // The face a person is renaming, and what they typed: one face's row is edited at a time.
    state renaming: Text = ""
    state draft: Text = ""
    state making_palette: Bool = false
    state palette_part: Int = 0
    state palette_name: Text = ""
    state paper: Text = "#f5ead6"
    state ink: Text = "#33291d"
    stack(fill, gap: .none) {
        ui.Scroll(fill_height: true) {
            page {
                stack(gap: .group) {
                    text("Reading settings", role: .title)
                    ui.Section("Text") {
                        stack(gap: .related) {
                            type_sample(lib, "", "", paper_of(lib, invoker), ink_of(lib, invoker))
                            type_sliders(lib)
                            reading_options(lib)
                            layout_options(lib)
                        }
                    }
                    ui.Section("Reading faces") {
                        stack(gap: .related) {
                            for f in lib.fonts.sort_by(.family) {
                                face_row(lib, f, renaming, draft)
                            }
                            ui.MenuButton("Add a face", icon: .plus) {
                                for family in fonts() {
                                    ui.MenuItem(font_family_title(family), sample: family) {
                                        on choose: add_font(lib, family)
                                    }
                                }
                            }
                        }
                    }
                    ui.Section("Watched folders") {
                        stack(gap: .related) {
                            for folder in lib.folders.sort_by(.path) {
                                ui.ListRow(
                                    title: if folder.name == "" {
                                        folder.path
                                    } else { folder.name },
                                    secondary: if folder.scan_failed {
                                        "Scan incomplete"
                                    } else { "Auto-import on" },
                                    icon: .folder,
                                ) {
                                    trailing: {
                                        ui.Button(
                                            if folder.scan_failed {
                                                "Retry"
                                            } else { "Scan folder" },
                                            icon: .refresh,
                                            icon_only: not folder.scan_failed,
                                            role: .plain,
                                        ) {
                                            on press: scan_folder(lib, folder.path)
                                        }
                                    }
                                    below: {
                                        if folder.scan_failed {
                                            text(
                                                "Check access to this folder and its EPUB files, then retry.",
                                                role: .caption,
                                            )
                                        }
                                    }
                                }
                            }
                            ui.Button("Watch a folder…", icon: .folder_open) {
                                on press: file.choose_folder(watch_folder(lib))
                            }
                        }
                    }
                    ui.Section("Page palettes") {
                        stack(gap: .related) {
                            let chosen = scheme_of(lib, invoker)?.name ?? ""
                            for s in lib.schemes.sort_by(.name) {
                                ui.ListRow(
                                    title: s.name,
                                    secondary: "Paper {s.page}, ink {s.ink}",
                                    icon: .palette,
                                    selected: s.name == chosen,
                                ) {
                                    on activate: set_scheme(lib, s.name)
                                    trailing: {
                                        if not s.builtin {
                                            ui.Button(
                                                "Delete {s.name}",
                                                icon: .trash_2,
                                                icon_only: true,
                                                role: .destructive,
                                            ) {
                                                on press: delete_scheme(lib, s)
                                            }
                                        }
                                    }
                                }
                            }
                            ui.Button("New palette", icon: .plus) {
                                on press: set(palette_name, "")
                                    .then(
                                        set(paper, paper_of(lib, invoker)),
                                    )
                                    .then(
                                        set(ink, ink_of(lib, invoker)),
                                    )
                                    .then(set(palette_part, 0))
                                    .then(
                                        set(making_palette, true),
                                    )
                            }
                        }
                    }
                }
            }
        }
        if making_palette {
            let taken = palette_taken(lib, palette_name)
            let same = paper.lower() == ink.lower()
            ui.ModalDialog(
                title: "New palette",
                open: true,
                primary: "Create and use",
                primary_enabled: palette_name.trim() != "" and not taken and not same,
                secondary: "Cancel",
            ) {
                body: {
                    stack(gap: .related) {
                        ui.TextInput(
                            bind: palette_name,
                            placeholder: "Palette name",
                            autofocus: true,
                        )
                        type_sample(lib, "", "", paper, ink)
                        ui.ToggleGroup(selected: palette_part, label: "Edit colour") {
                            ui.Segment("Paper")
                            ui.Segment("Ink")
                            on change(i): set(palette_part, i)
                        }
                        if palette_part == 0 {
                            ui.ColorPicker(bind: paper, label: "Paper", contrast_with: ink)
                        } else {
                            ui.ColorPicker(bind: ink, label: "Ink", contrast_with: paper)
                        }
                        if taken {
                            text("This palette name is already in use", role: .caption)
                        } else if same {
                            text("Choose different paper and ink colours", role: .caption)
                        } else {
                            text(
                                "Everyone can use this palette. Only your pages change.",
                                role: .caption,
                                secondary: true,
                            )
                        }
                    }
                }
                on act_primary: create_palette(lib, palette_name, paper, ink)
                    .then(set(making_palette, false))
                on act_secondary: set(making_palette, false)
                on dismiss: set(making_palette, false)
            }
        }
    }
}

/// One face the page can be set in: its row, and, for the face the page is set in, what it is
/// called, the family it is, whether the picker offers it, how large it reads, and the way to
/// rename it or take it away. A face that is not the page's is its row alone, so every face the
/// reader knows stands in the list at the height a window shows.
view face_row(lib: Library, f: Font, renaming: State<Text>, draft: State<Text>) {
    let scale = f.reader_size.get(invoker.id()) ?? f.size
    let visible = f.reader_shown.get(invoker.id()) ?? f.shown
    let chosen = my_face(lib, invoker) == f.family
    stack(gap: .tight) {
        ui.ListRow(
            item: f,
            title: font_title(f),
            secondary: "{f.family} at {scale}×",
            icon: .type,
            selected: chosen,
        ) {
            on activate: set_face(lib, f.family)
            trailing: {
                ui.Button(
                    if visible { "Hide" } else { "Show" },
                    icon: if visible { .eye_off } else { .eye },
                    size: .small,
                ) {
                    on press: set_font_shown(lib, f, not visible)
                }
            }
        }
        if chosen {
            ui.Slider(
                value: scale,
                label: "How large {font_title(f)} reads",
                min: 0.7,
                max: 1.4,
                step: 0.05,
                shows_value: true,
                percentage: true,
            ) {
                on change(size): set_font_size(lib, f, size)
            }
            row(gap: .related, align: .center) {
                ui.Button("Rename", icon: .pencil, size: .small) {
                    on press: set(draft, f.name).then(set(renaming, f.family))
                }
                if not f.builtin {
                    ui.Button("Remove", icon: .trash_2, size: .small, role: .destructive) {
                        on press: remove_font(lib, f)
                    }
                }
            }
            if renaming == f.family {
                row(gap: .related, align: .center) {
                    ui.TextInput(bind: draft, placeholder: "The name it shows as")
                    ui.Button("Save name", icon: .check) {
                        on press: rename_font(lib, f, draft).then(set(renaming, ""))
                    }
                    ui.Button("Cancel", icon: .x) {
                        on press: set(renaming, "")
                    }
                }
            }
        }
    }
}

/// Discover free EPUBs through the same provider the window searches.
view found_books(lib: Library, found: Collection<Found>) {
    let query = found.first()?.query ?? lib.online_query
    ui.Scroll(fill_height: true) {
        page {
            stack(gap: .group) {
                stack(gap: .related) {
                    row(align: .center, gap: .related) {
                        text("Project Gutenberg", role: .title)
                        spacer()
                        ui.SearchButton()
                    }
                    text(
                        "Search by title or author, or explore a collection of free EPUBs.",
                        secondary: true,
                    )
                    if lib.failed_query != "" {
                        ui.Banner(
                            "Couldn’t load books for “{lib.failed_query}”",
                            kind: .error,
                        )
                        ui.Button("Try again", icon: .search) {
                            on press: find_books(lib, lib.failed_query)
                        }
                    }
                    if query != "" {
                        row(align: .center, gap: .related, wrap: true) {
                            text("Results for “{query}”", secondary: true)
                            spacer()
                            ui.Button("Clear results", icon: .x, role: .plain, icon_only: true) {
                                on press: clear_found(lib)
                            }
                        }
                        if found.is_empty() {
                            ui.EmptyState(
                                "No EPUBs found",
                                icon: .book_open,
                                message: "Try a different title or author.",
                                inline: true,
                            )
                        } else {
                            stack(gap: .none) {
                                let downloads = catalogue_books(lib)
                                for f in found.sort_by(.title) {
                                    let held = catalogue_copy(downloads, f)
                                    stack(gap: .none) {
                                        ui.ListRow(
                                            item: f,
                                            title: f.title,
                                            secondary: display_author(f.author),
                                            note: if held != .none {
                                                .some("In library")
                                            } else if f.download_failed {
                                                .some("Download failed")
                                            } else { .none },
                                            value: f.language,
                                            picture: held?.cover ?? f.cover,
                                            aspect: .portrait,
                                            disclosure: true,
                                        ) {
                                            on activate: open(f)
                                        }
                                        ui.ContextMenu {
                                            ui.MenuItem("Preview", icon: .book_open) {
                                                on choose: open(f)
                                            }
                                            if let b = held {
                                                ui.MenuItem("Open in library", icon: .library) {
                                                    on choose: open(b)
                                                }
                                            } else {
                                                ui.MenuItem(
                                                    "Download and read",
                                                    icon: .cloud_download,
                                                ) {
                                                    on choose: download_found(lib, f)
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                ui.Section("Explore") {
                    ui.ListRow(
                        title: "Mystery",
                        secondary: "Arthur Conan Doyle",
                        icon: .search,
                        disclosure: true,
                    ) {
                        on activate: find_books(lib, "Arthur Conan Doyle")
                    }
                    ui.ListRow(
                        title: "Love and society",
                        secondary: "Jane Austen",
                        icon: .book_open,
                        disclosure: true,
                    ) {
                        on activate: find_books(lib, "Jane Austen")
                    }
                    ui.ListRow(
                        title: "Adventure",
                        secondary: "Jules Verne",
                        icon: .compass,
                        disclosure: true,
                    ) {
                        on activate: find_books(lib, "Jules Verne")
                    }
                }
            }
        }
    }
}

/// A result opened from system search or the catalogue. Download only on request.
view found_page(f: Found) {
    let lib = root Library
    let held = catalogue_copy(catalogue_books(lib), f)
    let byline = display_author(f.author)
    on show(b: Book): open(b)
    ui.NavShell(title: "Preview", content_kind: .reading) {
        actions: {
            ui.Button("Library", icon: .book_open, icon_only: true, role: .plain) {
                on press: open(lib)
            }
        }
        content: {
            ui.Scroll(fill_height: true) {
                page {
                    stack(gap: .group) {
                        stack(gap: .related) {
                            row(gap: .group, align: .center) {
                                stack(min: 6rem, max: 6rem) {
                                    ui.Image(
                                        src: held?.cover ?? f.cover,
                                        alt: f.title,
                                        jacket_title: held?.title ?? f.title,
                                        jacket_author: display_author(held?.author ?? f.author),
                                        fit: .contain,
                                        max: 6rem,
                                    )
                                }
                                stack(gap: .related, fill) {
                                    text("Project Gutenberg", role: .caption, secondary: true)
                                    text(f.title, role: .heading)
                                    text(byline, secondary: true)
                                    text(
                                        if f.language == "" {
                                            "EPUB"
                                        } else { "EPUB · {f.language}" },
                                        role: .caption,
                                        secondary: true,
                                    )
                                }
                            }
                            if let b = held {
                                ui.Button("Open in library", role: .primary, icon: .book_open) {
                                    on press: open(b)
                                }
                            } else {
                                if f.download_failed {
                                    ui.Banner(
                                        "Couldn’t download this book",
                                        message: "Check your connection and try again.",
                                        kind: .error,
                                    )
                                }
                                ui.Button(
                                    if f.download_failed {
                                        "Try again"
                                    } else { "Download and read" },
                                    role: .primary,
                                    icon: if f.download_failed {
                                        .refresh
                                    } else { .cloud_download },
                                ) {
                                    on press: download_found(lib, f)
                                }
                            }
                            if f.summary != "" {
                                text(f.summary, role: .reading)
                            }
                        }
                        if f.subjects != "" {
                            ui.Section("Subjects") {
                                text(f.subjects, secondary: true)
                            }
                        }
                    }
                }
            }
        }
    }
}

/// Navigate the window's search results in reading order.
template view find_line(
    chapters: List<Chapter>,
    words: Text,
    counts: List<Int>,
    section: State<Int>,
    found: State<List<Int>>,
    hit: State<Int>,
    reveal: State<List<Int>>,
    origin: State<List<Int>>,
    departure: List<Int>,
) {
    let count = counts.sum()
    let current = hit.clamp(0, (count - 1).max(0))
    row(gap: .related, align: .center, padding: .related) {
        text(matches_said(current, count), role: .caption, secondary: true)
        if count > 1 {
            let previous = if current == 0 { count - 1 } else { current - 1 }
            let following = if current + 1 == count { 0 } else { current + 1 }
            spacer()
            ui.Button("Previous match", icon: .arrow_up, icon_only: true, role: .plain) {
                on press: {
                    let target = match_at(chapters, words, counts, previous)
                    set(origin, if target.at(3) != .some(section) { departure } else { origin })
                        .then(set(hit, previous))
                        .then(set(found, target))
                        .then(set(section, target.at(3) ?? section))
                        .then(set(reveal, target.take(2)))
                }
            }
            ui.Button("Next match", icon: .arrow_down, icon_only: true, role: .plain) {
                on press: {
                    let target = match_at(chapters, words, counts, following)
                    set(origin, if target.at(3) != .some(section) { departure } else { origin })
                        .then(set(hit, following))
                        .then(set(found, target))
                        .then(set(section, target.at(3) ?? section))
                        .then(set(reveal, target.take(2)))
                }
            }
        }
    }
}

// Show the current passage without paging through a second copy of the chapter.
fn reading_excerpt(b: Book, chapter: Int, block: Int, character: Int) -> Text {
    let lines = chapter_lines(b, chapter)
    let line = lines.at(block) ?? ""
    let start = character.clamp(0, line.len())
    let here = line.slice(start, line.len()).trim()
    let next = (lines.at(block + 1) ?? "").trim()
    let heading = b.chapters.at(chapter)?.title ?? ""
    passage_preview(if (here == "" or line.trim() == heading) and next != "" { next } else { here })
}

// Measurements can arrive after a second scrub or swipe. Keep the last
// confirmed excerpt until the reader answers the exact request on screen.
fn location_result(
    previous: List<Int>,
    position: List<Int>,
    target: Int,
    requested: Int,
) -> List<Int> {
    if position.at(4) == .some(requested) and position.at(5) == .some(target) {
        position
    } else { previous }
}

// Keep both sides of a swipe at their last inspected passage.
fn location_sample(
    b: Book,
    index: Int,
    live: Int,
    passage: List<Int>,
    other: List<Int>,
) -> List<Text> {
    if index < 0 or index >= b.chapters.len() {
        []
    } else {
        let heading = b.chapters.at(index)?.title ?? ""
        let position = if index == live {
            passage
        } else if other.at(5) == .some(index) { other } else { [0, 0] }
        let words = if let block = position.at(0) {
            reading_excerpt(b, index, block, position.at(1) ?? 0)
        } else { "" }
        [heading, if words == heading { "" } else { words }]
    }
}

template view type_sample(lib: Library, words: Text, language: Text, paper: Text, ink: Text) {
    ui.Reading(
        sample: if words == "" {
            "The last light lingered on the water. Across the bay, the first lamps appeared in the windows."
        } else { words },
        scale: reading_scale(lib, invoker),
        spacing: my_line_spacing(lib, invoker),
        justified: my_justified(lib, invoker),
        face: my_face(lib, invoker),
        margin: my_margin(lib, invoker),
        language: language,
        paper: paper,
        ink: ink,
    )
}

template view type_sliders(lib: Library) {
    stack(gap: .related) {
        row(gap: .related, align: .center) {
            stack(min: 6rem, max: 6rem, gap: .none) {
                text("Text size")
            }
            ui.Slider(
                value: my_text_size(lib, invoker).clamp(0.8, 2.0),
                label: "Text size",
                min: 0.8,
                max: 2.0,
                step: 0.1,
                shows_value: true,
                percentage: true,
                fill,
            ) {
                on change(size): set_text_size(lib, size)
            }
        }
        row(gap: .related, align: .center) {
            stack(min: 6rem, max: 6rem, gap: .none) {
                text("Line spacing")
            }
            ui.Slider(
                value: my_line_spacing(lib, invoker).clamp(0.95, 1.6),
                label: "Line spacing",
                min: 0.95,
                max: 1.6,
                step: 0.05,
                shows_value: true,
                percentage: true,
                fill,
            ) {
                on change(spacing): set_line_spacing(lib, spacing)
            }
        }
    }
}

template view reading_options(lib: Library) {
    stack(gap: .related) {
        ui.Toggle("Justified paragraphs", shown: my_justified(lib, invoker)) {
            on check(on): set_justified(lib, on)
        }
        ui.Toggle("Animate page turns", shown: my_animate_turns(lib, invoker)) {
            on check(on): animate_pages(lib, on)
        }
        ui.Toggle("Hide controls while reading", shown: my_auto_hide(lib, invoker)) {
            on check(on): hide_controls(lib, on)
        }
        ui.Button("Reset reading settings", icon: .rotate_ccw, role: .plain) {
            on press: reset_reading(lib)
        }
    }
}

template view layout_options(lib: Library) {
    let mode = my_reading_mode(lib, invoker)
    let margin = my_margin(lib, invoker)
    row(gap: .related, align: .center, wrap: true) {
        text("Layout")
        spacer()
        ui.MenuButton(
            if mode == "paged" {
                "One page"
            } else if mode == "continuous" { "Scrolled" } else { "Two pages" },
        ) {
            for i in [0, 1, 2] {
                ui.MenuItem(
                    if i == 0 { "One page" } else if i == 1 { "Two pages" } else { "Scrolled" },
                    checked: mode_index(mode) == i,
                ) {
                    on choose: set_reading_mode_index(lib, i)
                }
            }
        }
    }
    row(gap: .related, align: .center, wrap: true) {
        text("Margins")
        spacer()
        ui.MenuButton(
            if margin == "narrow" {
                "Narrow"
            } else if margin == "wide" { "Wide" } else { "Medium" },
        ) {
            for i in [0, 1, 2] {
                ui.MenuItem(
                    if i == 0 { "Narrow" } else if i == 1 { "Medium" } else { "Wide" },
                    checked: margin_index(margin) == i,
                ) {
                    on choose: set_margin_index(lib, i)
                }
            }
        }
    }
}

/// Typography, layout and colour are the same controls at every window size.
view reader_settings_panel(
    lib: Library,
    show_settings: State<Bool>,
    b: Book,
    chapter: Int,
    block: Int,
    character: Int,
) {
    let themes = lib.schemes.sort_by(.name)
    let names = themes.map(s -> s.name)
    let current_theme = scheme_of(lib, invoker)?.name ?? my_scheme(lib, invoker)
    let current_font = match lib.fonts.find(f -> f.family == my_face(lib, invoker)) {
        .some(f) => font_title(f),
        .none => font_family_title(my_face(lib, invoker)),
    }
    ui.ModalDialog(title: "Reading settings", open: show_settings, secondary: "Done") {
        on act_secondary: set(show_settings, false)
        on dismiss: set(show_settings, false)
        stack(gap: .related) {
            if show_settings {
                type_sample(
                    lib,
                    reading_excerpt(b, chapter, block, character),
                    b.language,
                    paper_of(lib, invoker),
                    ink_of(lib, invoker),
                )
            }
            row(gap: .related, align: .center, wrap: true) {
                text("Theme")
                spacer()
                text(current_theme, secondary: true)
            }
            row(gap: .related, align: .center, padding: .tight) {
                ui.ColorSwatchPicker(
                    swatches: themes.map(s -> s.page),
                    inks: themes.map(s -> s.ink),
                    names: names,
                    columns: 5,
                    selected: names.index_of(current_theme) ?? -1,
                    label: "Theme",
                ) {
                    on change(i): choose_scheme(lib, names, i)
                }
            }
            type_sliders(lib)
            row(gap: .related, align: .center, wrap: true) {
                text("Font")
                spacer()
                ui.MenuButton(current_font, icon: .type) {
                    for f in shown_fonts(lib, invoker) {
                        ui.MenuItem(
                            font_title(f),
                            checked: my_face(lib, invoker) == f.family,
                            sample: f.family,
                        ) {
                            on choose: set_face(lib, f.family)
                        }
                    }
                }
            }
            layout_options(lib)
            reading_options(lib)
            ui.Button("All settings", icon: .settings, role: .plain) {
                on press: set(show_settings, false).then(open(lib, view: library_settings))
            }
        }
    }
}

// Sort from the least to the most significant part of a passage address.
fn reading_order(marks: List<Mark>) -> List<Mark> {
    marks.sort_by(.start).sort_by(.block).sort_by(.chapter)
}

/// Filterable in-reader annotations & comments drawer for the open book.
view annotations_panel(
    b: Book,
    marks_filter: State<Int>,
    chapter: State<Int>,
    reveal: State<List<Int>>,
    origin: State<List<Int>>,
    departure: List<Int>,
    show_marks: State<Bool>,
) {
    state editing: Text = ""
    state replying: Bool = false
    state draft: RichText = RichText("")
    state original: RichText = RichText("")
    if editing != "" {
        if let m = b.marks.find(x -> x.id == editing) {
            let is_comment = m.kind == "comment"
            let prior = revision_of(original)
            let changed = not replying and prior != revision_of(m.text)
            ui.ModalDialog(
                title: if replying {
                    "Comment"
                } else if is_comment {
                    "Edit comment"
                } else if m.kind == "highlight" { "Add note" } else { "Edit note" },
                open: show_marks,
                primary: if replying {
                    "Send comment"
                } else if is_comment { "Save comment" } else { "Save note" },
                primary_enabled: draft.text.trim() != ""
                    and not changed
                    and (replying or revision_of(draft) != prior),
                secondary: "Cancel",
            ) {
                on act_secondary: set(editing, "")
                on dismiss: set(editing, "")
                on act_primary: if replying {
                    comment(b, m, draft).then(set(editing, ""))
                } else {
                    edit_mark_text(b, m, draft, .some(prior))
                        .then(
                            set(
                                marks_filter,
                                if marks_filter == 1 and m.kind == "highlight" {
                                    2
                                } else { marks_filter },
                            ),
                        )
                        .then(set(editing, ""))
                }
                stack(gap: .group) {
                    text(passage_preview(m.excerpt), role: .reading)
                    if replying and m.kind == "note" {
                        text(m.text.text, secondary: true)
                    }
                    rich_input(
                        bind: draft,
                        placeholder: if replying {
                            "Write a comment"
                        } else if is_comment {
                            "Edit your comment"
                        } else { "Write a note on the passage" },
                    )
                    if changed {
                        text("Updated while you were writing", role: .label)
                        text(m.text.text)
                        ui.Button("Copy draft", icon: .copy) {
                            on press: copy_passage(draft.text)
                        }
                        ui.Button("Use latest version", icon: .refresh) {
                            on press: set(original, m.text).then(set(draft, m.text))
                        }
                    }
                }
            }
        } else {
            ui.ModalDialog(title: "Annotation removed", open: show_marks, secondary: "Close") {
                on dismiss: set(editing, "")
                on act_secondary: set(editing, "")
                text("This passage is no longer saved.")
                if draft.text.trim() != "" {
                    text(draft.text)
                    ui.Button("Copy draft", icon: .copy) {
                        on press: copy_passage(draft.text)
                    }
                }
            }
        }
    } else {
        let replies = b.marks.filter(m -> m.kind == "comment")
        let filtered = if marks_filter == 1 {
            b.marks.filter(m -> m.kind == "highlight")
        } else if marks_filter == 2 {
            b.marks.filter(m -> m.kind == "note")
        } else if marks_filter == 3 {
            b.marks.filter(m -> m.kind == "bookmark")
        } else { b.marks.filter(m -> m.kind != "comment") }
        ui.ModalDialog(title: "Annotations", open: show_marks, secondary: "Close") {
            on act_secondary: set(show_marks, false)
            on dismiss: set(show_marks, false)
            stack(gap: .related) {
                row(gap: .related, align: .center) {
                    ui.MenuButton(
                        if marks_filter == 1 {
                            "Highlights"
                        } else if marks_filter == 2 {
                            "Notes"
                        } else if marks_filter == 3 { "Bookmarks" } else { "All" },
                        icon: .list,
                    ) {
                        ui.MenuItem("All", checked: marks_filter == 0) {
                            on choose: set(marks_filter, 0)
                        }
                        ui.MenuItem("Highlights", checked: marks_filter == 1) {
                            on choose: set(marks_filter, 1)
                        }
                        ui.MenuItem("Notes", checked: marks_filter == 2) {
                            on choose: set(marks_filter, 2)
                        }
                        ui.MenuItem("Bookmarks", checked: marks_filter == 3) {
                            on choose: set(marks_filter, 3)
                        }
                    }
                    spacer()
                    text("{filtered.len()}", role: .caption, secondary: true)
                }
                if filtered.is_empty() {
                    text(
                        if marks_filter == 3 {
                            "No bookmarks yet. Use the bookmark on the page to save your place."
                        } else if marks_filter == 2 {
                            "No notes yet. Select a passage and choose Add note."
                        } else if marks_filter == 1 {
                            "No highlights yet. Select a passage and choose Highlight."
                        } else {
                            "No annotations yet. Select a passage to highlight or add a note."
                        },
                        secondary: true,
                    )
                } else {
                    let ordered = reading_order(filtered)
                    for m in ordered {
                        if ordered.first() != .some(m) {
                            divider()
                        }
                        mark_line(
                            b,
                            m,
                            replies,
                            editing,
                            replying,
                            draft,
                            original,
                            chapter,
                            reveal,
                            origin,
                            departure,
                            show_marks,
                        )
                    }
                }
            }
        }
    }
}

view book_page(b: Book) {
    // Progress is the shared resume point. Window measurements and navigation
    // belong to this reading session, including while another window reflows.
    state chapter: Int = my_chapter(b, invoker) kept
    state page: Int = my_page(b, invoker) kept
    state place: Float = my_place(b, invoker) kept
    state reveal: List<Int> = [] kept
    // The other window of this book can move the synced resume point independently.
    state visible: List<Int> = [] kept
    state end_chapter: Int = -1 kept
    state visible_chapter: Int = -1 kept
    // Hold one chapter, block and character through a detour, even as the book reflows.
    state origin: List<Int> = [] kept
    state pages: Int = 1 kept
    state seeking: Bool = false kept
    state destination: Int = 0 kept
    state draft_page: Int = 0 kept
    state draft_place: Float = 0.0 kept
    state inspected: List<Int> = [] kept
    // Keep a separate draft for the chapter being explored. Swiping back
    // restores the open chapter's slider without moving the live bookmark.
    state away: List<Int> = [] kept
    state other: List<Int> = [] kept
    // In-reader quick settings and annotations panels.
    state show_settings: Bool = false kept
    state show_marks: Bool = false kept
    state marks_filter: Int = 0
    // The words the window's search holds, and which of the passages they were found in the
    // person stands at.
    state find: Text = "" kept
    state find_start: List<Int> = [] kept
    state hit: Int = 0 kept
    state counts: List<Int> = [] kept
    state found: List<Int> = [] kept
    // The passage selected: each range's block, first and last character, in threes.
    // A selection belongs to this page layout. Only saving the mark
    // publishes the passage and its note to the book.
    state picked: List<Int> = [] kept
    state pick_color: Text = "#f5d76e"
    state noting: Bool = false kept
    state custom_colour: Bool = false kept
    state note_text: RichText = RichText("") kept
    // What the book's own details are edited to before they are saved.
    state details: Option<Book> = .none
    state filing: List<Text> = []
    state original: List<Text> = []
    state edit_title: Text = ""
    state edit_author: Text = ""
    state edit_subject: Text = ""
    state edit_language: Text = ""
    let lib = root Library
    let mode = my_reading_mode(lib, invoker)
    let open_chapter = b.chapters.at(chapter)
    let chapter_name = open_chapter?.title ?? ""
    let chapter_marks = b.marks.filter(m -> m.chapter == chapter)
    let all_marks_count = b.marks.filter(m -> m.kind != "comment").len()
    let bookmarks = b.marks.filter(m -> m.kind == "bookmark")
    let location = if reveal.len() >= 2 {
        reveal
    } else if visible.is_empty() { resume_location(b, invoker) } else { visible }
    let block_here = location.at(0) ?? my_block(b, invoker)
    let character = location.at(1) ?? 0
    let departure = if origin.is_empty() and not location.is_empty() {
        [chapter, block_here, character]
    } else { origin }
    // Reading resolves a match against the measured page. A highlight on
    // this page should neither create a return button nor replace a detour.
    let after_match = if origin.is_empty()
        and found.at(3) == .some(chapter)
        and reveal == found.take(2) {
        find_start
    } else { origin }
    let marked = bookmark_at(b, chapter, block_here, character) != .none
    let notes = b.marks.filter(m -> m.kind == "note" or m.kind == "comment")
    let total_chapters = b.chapters.len().max(1)
    let fraction = if visible_chapter == chapter { passage_fraction(visible) } else { -1.0 }
    let within = if fraction >= 0.0 {
        fraction
    } else if let saved = my_progress(b, invoker) {
        if saved.chapter == chapter { saved_fraction(saved) } else { 0.0 }
    } else { 0.0 }
    let final_chapter = chapter == total_chapters - 1
    let last = final_chapter and end_chapter == chapter
    let finished = finished_by(b, invoker)
    let book_share = if last and finished { 1.0 } else { book_progress(b, chapter, within) }
    let book_pct = if last and finished { 100 } else { (book_share * 100.0).to_int().min(99) }
    let target = destination.clamp(0, total_chapters - 1)
    let same = target == chapter
    let scrolling = mode == "continuous"
    let draft = draft_page.clamp(0, pages.max(1) - 1)
    let extent = if other.at(5) == .some(target) { other.at(6) ?? 0 } else { 0 }
    let target_pages = if same { pages } else { extent.max(1) }
    let away_at = if away.at(0) == .some(target) { away.at(1) ?? 0 } else { 0 }
    let target_page = if scrolling {
        0
    } else if same { draft } else { away_at.clamp(0, target_pages - 1) }
    let target_place = if not scrolling {
        0.0
    } else if same {
        draft_place
    } else {
        away_at.clamp(0, extent).to_float() / 100.0
    }
    let unchanged = if scrolling { draft_place == place } else { draft == page }
    let current = same and unchanged
    let requested = if not same {
        away_at
    } else if scrolling { (draft_place * 100.0 + 0.5).to_int() } else { draft }
    ui.NavShell(
        content_kind: .reading,
        title: b.title,
        title_short: if chapter_name != "" and chapter_name.len() <= 8 {
            chapter_name
        } else { "Ch {chapter + 1}" },
        sidebar_title: "Contents",
        sidebar_open: false,
        sidebar_collapse: .drawer,
    ) {
        on search(words: Text): {
            let start = if find_start.is_empty() {
                [chapter, block_here, character]
            } else { find_start }
            let totals = count_matches(b.chapters, words)
            let first = first_hit(
                b.chapters,
                words,
                totals,
                start.at(0) ?? chapter,
                start.at(1) ?? 0,
                start.at(2) ?? 0,
            )
            let target = match_at(b.chapters, words, totals, first)
            let next = target.at(3) ?? chapter
            set(find_start, if words.trim() == "" { [] } else { start })
                .then(
                    set(origin, if next != chapter and origin.is_empty() { start } else { origin }),
                )
                .then(set(find, words))
                .then(set(counts, totals))
                .then(set(hit, first))
                .then(set(found, target))
                .then(set(chapter, next))
                .then(set(reveal, target.take(2)))
        }
        actions: {
            // Search inside this book: the same search, narrowed to the chapters it holds, so
            // a passage found opens here at it.
            ui.SearchButton()
            ui.Button(
                "Annotations",
                icon: .highlighter,
                toggled: show_marks,
                count: all_marks_count,
            ) {
                on press: set(show_marks, not show_marks).then(set(show_settings, false))
            }
            ui.MenuButton("Book options", icon: .book_open, icon_only: true) {
                book_commands(
                    b,
                    details,
                    original,
                    edit_title,
                    edit_author,
                    edit_subject,
                    edit_language,
                    filing,
                )
            }
        }
        sidebar_actions: {
            ui.Button(
                "Favorite",
                icon: .star,
                icon_only: true,
                role: .plain,
                toggled: b.favorites.any(w -> w == invoker),
            ) {
                on press: toggle_favorite(b)
            }
        }
        sidebar: {
            ui.Scroll(fill_height: true) {
                stack(gap: .related, padding: .related) {
                    stack(gap: .related, padding: .related) {
                        row(align: .center, gap: .related) {
                            stack(min: 4rem, max: 4rem) {
                                ui.Image(
                                    src: b.cover,
                                    alt: "",
                                    jacket_title: b.title,
                                    jacket_author: author_of(b),
                                    fit: .contain,
                                    max: 4rem,
                                )
                            }
                            stack(fill, gap: .tight) {
                                text(passage_preview(b.title), role: .heading)
                                text(author_of(b), role: .caption, secondary: true)
                            }
                            ui.ContextMenu {
                                book_commands(
                                    b,
                                    details,
                                    original,
                                    edit_title,
                                    edit_author,
                                    edit_subject,
                                    edit_language,
                                    filing,
                                )
                            }
                        }
                        ui.ProgressBar(value: book_share, accessible_name: "Reading progress")
                        row(gap: .related, align: .center) {
                            text(
                                "Chapter {chapter + 1} of {total_chapters}",
                                role: .caption,
                                secondary: true,
                            )
                            spacer()
                            text("{book_pct}%", role: .caption)
                        }
                    }
                    ui.NavList(selected: "{chapter}") {
                        for c in b.chapters {
                            ui.NavItem("{b.chapters.index_of(c) ?? 0}", c.title, item: c) {
                                on select: set(origin, departure)
                                    .then(read_chapter(b, c))
                                    .then(
                                        set(chapter, b.chapters.index_of(c) ?? 0),
                                    )
                                    .then(set(page, 0))
                                    .then(set(place, 0.0))
                                    .then(set(reveal, []))
                            }
                        }
                    }
                    if not bookmarks.is_empty() {
                        ui.Section("Bookmarks") {
                            for m in reading_order(bookmarks) {
                                ui.ListRow(
                                    item: m,
                                    title: m.excerpt,
                                    secondary: "Chapter {m.chapter + 1}",
                                    icon: .bookmark,
                                ) {
                                    on activate: set(origin, departure)
                                        .then(
                                            set(chapter, m.chapter),
                                        )
                                        .then(
                                            set(reveal, [m.block, m.start]),
                                        )
                                        .then(
                                            show_passage(b, m.chapter, m.block, m.start),
                                        )
                                }
                            }
                        }
                    }
                    if not notes.is_empty() {
                        ui.Section("Notes") {
                            for m in reading_order(notes) {
                                ui.ListRow(
                                    item: m,
                                    title: m.excerpt,
                                    secondary: m.text.text,
                                    icon: .pencil,
                                ) {
                                    on activate: set(origin, departure)
                                        .then(
                                            set(chapter, m.chapter),
                                        )
                                        .then(
                                            set(reveal, [m.block, m.start]),
                                        )
                                        .then(
                                            show_passage(b, m.chapter, m.block, m.start),
                                        )
                                }
                            }
                        }
                    }
                }
            }
        }
        content: {
            if let open = open_chapter {
                let compact = space.width < 38.0
                let layout_mode = if compact and mode == "two_up" { "paged" } else { mode }
                let paged = layout_mode != "continuous"
                let numbered = paged and pages > 1
                let page_number = if page < 0 { pages } else { (page + 1).min(pages) }
                let can_go_back = paged and page > 0 or chapter > 0
                let can_go_forward = not final_chapter or page < pages - 1
                // Only send a neighbouring chapter at the edge facing it.
                // The reading surface sets its type on the first drag.
                let animate = my_animate_turns(lib, invoker)
                let before = animate and paged and chapter > 0 and page == 0
                let after = animate and paged and end_chapter == chapter and not final_chapter
                let previous = (chapter - 1).max(0)
                let following = (chapter + 1).min(total_chapters - 1)
                stack(fill, gap: .none, padding: .none) {
                    if find.trim() != "" {
                        find_line(
                            b.chapters,
                            find,
                            counts,
                            chapter,
                            found,
                            hit,
                            reveal,
                            origin,
                            if origin.is_empty() { find_start } else { origin },
                        )
                    }
                    ui.Reading(
                        section_before: if before { b.chapters.at(previous)?.body },
                        section_after: if after { b.chapters.at(following)?.body },
                        highlights_before: if before {
                            passage_bands(b.marks.filter(m -> m.chapter == previous))
                        } else { [] },
                        highlights_after: if after {
                            passage_bands(b.marks.filter(m -> m.chapter == following))
                        } else { [] },
                        value: open.body,
                        scale: reading_scale(lib, invoker),
                        spacing: my_line_spacing(lib, invoker),
                        justified: my_justified(lib, invoker),
                        face: my_face(lib, invoker),
                        language: b.language,
                        mode: layout_mode,
                        section: chapter,
                        section_count: total_chapters,
                        resume: resume_location(b, invoker),
                        flush: true,
                        margin: my_margin(lib, invoker),
                        bookmarked: marked,
                        animate_turns: animate,
                        immersive: my_auto_hide(lib, invoker)
                            and not seeking
                            and not show_settings
                            and not show_marks
                            and details == .none
                            and picked.is_empty()
                            and find.trim() == "",
                        page: page,
                        place: place,
                        preview_at: if seeking and not current { requested },
                        preview_section: if seeking and not same { target },
                        preview_value: if seeking and not same { b.chapters.at(target)?.body },
                        reveal: reveal.at(0),
                        reveal_character: reveal.at(1),
                        active_match: if found.at(3) == .some(chapter) {
                            found.take(3)
                        } else { [] },
                        paper: paper_of(lib, invoker),
                        ink: ink_of(lib, invoker),
                        highlights: passage_bands(chapter_marks),
                        fill,
                    ) {
                        on boundary(step: Int): set(page, if step < 0 and paged { -1 } else { 0 })
                            .then(
                                set(place, if step < 0 and not paged { 1.0 } else { 0.0 }),
                            )
                            .then(
                                set(chapter, (chapter + step).clamp(0, total_chapters - 1)),
                            )
                            .then(set(reveal, []))
                            .then(set(picked, []))
                            .then(set(noting, false))
                        on at_end(reached: Bool): set(
                            end_chapter,
                            if reached { chapter } else { -1 },
                        )
                        on previewed(position: List<Int>): set(
                                inspected,
                                if seeking and same and not current {
                                    location_result(inspected, position, target, requested)
                                } else { inspected },
                            )
                            .then(
                                set(
                                    other,
                                    if seeking and not same {
                                        location_result(other, position, target, requested)
                                    } else { other },
                                ),
                            )
                        // Accept navigation during input. A later layout can update the
                        // bookmark, but must never send the window back to an older page.
                        on turned(p: Int, top: Int): set(
                                origin,
                                if p != page { after_match } else { origin },
                            )
                            .then(set(page, p))
                            .then(set(reveal, []))
                            .then(
                                set(
                                    visible,
                                    if visible.at(0) == .some(top) { visible } else { [top] },
                                ),
                            )
                        on moved(at: Float): set(origin, after_match)
                            .then(set(place, at))
                            .then(set(reveal, []))
                        on pages(n: Int): set(pages, n.max(1))
                        on showing(seeing: List<Int>): set(visible, seeing)
                            .then(set(visible_chapter, chapter))
                        on positioned(seeing: List<Int>, fraction: Float): saw_blocks(
                            b,
                            seeing,
                            chapter,
                            fraction,
                        )
                        on selected(at: List<Int>): set(picked, at)
                            .then(set(noting, false))
                            .then(set(note_text, RichText("")))
                            .then(set(custom_colour, false))
                    }
                    row(
                        gap: if compact and not origin.is_empty() { .none } else { .related },
                        align: .center,
                        padding: .related,
                    ) {
                        ui.Button(
                            "Reading settings",
                            icon: .sliders_horizontal,
                            icon_only: true,
                            toggled: show_settings,
                        ) {
                            on press: set(show_settings, true).then(set(show_marks, false))
                        }
                        if let source = origin.at(0) {
                            let block = origin.at(1) ?? 0
                            let offset = origin.at(2) ?? 0
                            ui.Button(
                                "Return to passage",
                                icon: .undo_2,
                                icon_only: space.width < 52.0,
                                role: .plain,
                                description: "Chapter {source + 1}",
                            ) {
                                on press: show_passage(b, source, block, offset)
                                    .then(set(chapter, source))
                                    .then(
                                        set(reveal, [block, offset]),
                                    )
                                    .then(set(origin, []))
                            }
                        }
                        spacer()
                        ui.Button(
                            if paged { "Previous" } else { "Previous chapter" },
                            icon: .chevron_left,
                            icon_only: true,
                            enabled: can_go_back,
                            description: if not can_go_back {
                                "Already at the beginning of the book"
                            } else if not paged or page == 0 {
                                b.chapters.at(previous)?.title ?? ""
                            },
                        ) {
                            on press: if paged and page > 0 {
                                set(page, page - 1).then(set(reveal, []))
                            } else {
                                set(chapter, previous)
                                    .then(
                                        set(page, if paged { -1 } else { 0 }),
                                    )
                                    .then(set(place, 0.0))
                                    .then(set(reveal, []))
                            }
                        }
                        ui.Button(
                            if compact {
                                if numbered and space.width >= 24.0 and pages < 100 {
                                    "Page {page_number} of {pages}"
                                } else if numbered and space.width >= 21.0 {
                                    "Page {page_number}"
                                } else { "{book_pct}%" }
                            } else if numbered {
                                "Page {page_number} of {pages} · {book_pct}%"
                            } else {
                                "Chapter {chapter + 1} of {total_chapters} · {book_pct}%"
                            },
                            role: .plain,
                            icon: .chevron_down,
                            description: if numbered and compact {
                                "Go to location · Chapter {chapter + 1} of {total_chapters} · {book_pct}%"
                            } else { "Go to location" },
                        ) {
                            on press: set(inspected, [])
                                .then(set(away, []))
                                .then(set(other, []))
                                .then(set(destination, chapter))
                                .then(set(draft_page, page.max(0)))
                                .then(set(draft_place, place))
                                .then(set(seeking, true))
                        }
                        if last {
                            ui.Button(
                                if finished { "Mark as reading" } else { "Mark finished" },
                                icon: .circle_check,
                                icon_only: compact,
                                toggled: finished,
                            ) {
                                on press: toggle_finished(b)
                            }
                        } else if final_chapter and not paged {
                            ui.Button("Go to end", icon: .arrow_down, icon_only: compact) {
                                on press: set(origin, departure)
                                    .then(
                                        seek_to(b, chapter, 0, 1.0),
                                    )
                                    .then(set(place, 1.0))
                                    .then(set(reveal, []))
                            }
                        } else {
                            ui.Button(
                                if paged { "Next" } else { "Next chapter" },
                                enabled: can_go_forward,
                                description: if not can_go_forward {
                                    "Already at the end of the book"
                                } else if page >= pages - 1 {
                                    b.chapters.at(following)?.title ?? ""
                                },
                                icon: .chevron_right,
                                icon_only: true,
                            ) {
                                on press: if paged and page < pages - 1 {
                                    set(page, page + 1).then(set(reveal, []))
                                } else {
                                    set(chapter, following)
                                        .then(set(page, 0))
                                        .then(
                                            set(place, 0.0),
                                        )
                                        .then(
                                            set(reveal, []),
                                        )
                                }
                            }
                        }
                        spacer()
                        ui.Button(
                            "Bookmark this page",
                            icon: .bookmark,
                            icon_only: true,
                            toggled: marked,
                        ) {
                            on press: toggle_bookmark(b, chapter, block_here, character)
                        }
                    }
                }
            }
        }
    }
    // Keep the presentation alive through dismissal. Only an open picker
    // needs chapter menus, measurements and the three neighbouring excerpts.
    ui.ModalDialog(
        title: "Go to location",
        open: seeking,
        primary: "Go",
        secondary: "Cancel",
        primary_enabled: same or requested == 0 or other.at(5) == .some(target),
    ) {
        on dismiss: set(seeking, false)
        on act_secondary: set(seeking, false)
        on act_primary: if current {
            set(seeking, false)
        } else {
            set(origin, departure)
                .then(seek_to(b, target, target_page, target_place))
                .then(set(chapter, target))
                .then(set(page, target_page))
                .then(set(place, target_place))
                .then(set(reveal, []))
                .then(set(seeking, false))
        }
        if seeking {
            // A slider can move again before the previous measurement arrives.
            let position = if same { inspected } else { other }
            let measured = not current
                and position.at(4) == .some(requested)
                and position.at(5) == .some(target)
            let preview = if current {
                book_share
            } else if measured {
                book_progress(b, target, passage_fraction(position))
            } else if scrolling {
                book_progress(b, target, target_place)
            } else {
                book_progress(b, target, target_page.to_float() / target_pages.max(1).to_float())
            }
            let percent = if current { book_pct } else { (preview * 100.0).to_int().min(99) }
            stack(gap: .related) {
                let passage = if unchanged {
                    [block_here, character]
                } else if inspected.at(5) == .some(chapter) { inspected } else { [0, 0] }
                let sample = location_sample(b, target, chapter, passage, other)
                if total_chapters > 1 {
                    row(align: .center, gap: .none) {
                        ui.Button(
                            "Previous chapter",
                            icon: .chevron_left,
                            icon_only: true,
                            role: .plain,
                            enabled: target > 0,
                            description: if target == 0 {
                                "Already at the beginning of the book"
                            } else { b.chapters.at(target - 1)?.title ?? "" },
                        ) {
                            on press: set(destination, (target - 1).max(0))
                        }
                        spacer()
                        ui.MenuButton("Chapter {target + 1} of {total_chapters}", role: .plain) {
                            for c in b.chapters {
                                let index = b.chapters.index_of(c) ?? 0
                                ui.MenuItem(
                                    if c.title == "" { "Chapter {index + 1}" } else { c.title },
                                    checked: index == target,
                                ) {
                                    on choose: set(destination, index)
                                }
                            }
                        }
                        spacer()
                        ui.Button(
                            "Next chapter",
                            icon: .chevron_right,
                            icon_only: true,
                            role: .plain,
                            enabled: target + 1 < total_chapters,
                            description: if target + 1 == total_chapters {
                                "Already at the end of the book"
                            } else { b.chapters.at(target + 1)?.title ?? "" },
                        ) {
                            on press: set(destination, (target + 1).min(total_chapters - 1))
                        }
                    }
                }
                ui.Reading(
                    sample: sample.at(1) ?? "",
                    sample_heading: sample.at(0),
                    sample_before: location_sample(b, target - 1, chapter, passage, other),
                    sample_after: location_sample(b, target + 1, chapter, passage, other),
                    section: target,
                    section_count: total_chapters,
                    paper: paper_of(lib, invoker),
                    ink: ink_of(lib, invoker),
                    margin: my_margin(lib, invoker),
                    scale: 0.85,
                    face: my_face(lib, invoker),
                    language: b.language,
                    animate_turns: my_animate_turns(lib, invoker),
                ) {
                    on boundary(step: Int): set(
                        destination,
                        (target + step).clamp(0, total_chapters - 1),
                    )
                }
                // Leave room for the thumb beyond both ends of the track.
                stack(gap: .none, padding: .related) {
                    row(align: .center, gap: .related, wrap: true) {
                        text(
                            if scrolling and (same or extent > 0) {
                                "{(target_place * 100.0 + 0.5).to_int()}% through chapter"
                            } else if not scrolling and target_pages > 1 {
                                "Page {target_page + 1} of {target_pages}"
                            } else { "Start of chapter" },
                            role: .caption,
                            secondary: true,
                        )
                        spacer()
                        text(
                            if not current and not measured and requested > 0 {
                                "≈{percent}% of book"
                            } else { "{percent}% of book" },
                            role: .caption,
                        )
                    }
                    let adjustable = if scrolling { same or extent > 0 } else { target_pages > 1 }
                    if adjustable or not same {
                        row(align: .center, gap: .related) {
                            if adjustable {
                                stack(fill, gap: .none) {
                                    ui.Slider(
                                        value: if scrolling {
                                            target_place * 100.0
                                        } else { (target_page + 1).to_float() },
                                        label: if scrolling {
                                            "Position in chapter"
                                        } else { "Page in chapter" },
                                        min: if scrolling { 0.0 } else { 1.0 },
                                        max: if scrolling {
                                            100.0
                                        } else { target_pages.to_float() },
                                        step: 1.0,
                                    ) {
                                        on change(n): set(
                                                draft_page,
                                                if same and not scrolling {
                                                    n.to_int() - 1
                                                } else { draft_page },
                                            )
                                            .then(
                                                set(
                                                    draft_place,
                                                    if same and scrolling {
                                                        n / 100.0
                                                    } else { draft_place },
                                                ),
                                            )
                                            .then(
                                                set(
                                                    away,
                                                    if same {
                                                        away
                                                    } else {
                                                        [
                                                            target,
                                                            if scrolling {
                                                                n.to_int()
                                                            } else { n.to_int() - 1 },
                                                        ]
                                                    },
                                                ),
                                            )
                                    }
                                }
                            }
                            if not same {
                                ui.Button(
                                    "Current chapter",
                                    icon: .undo_2,
                                    icon_only: adjustable,
                                    role: .plain,
                                ) {
                                    on press: set(destination, chapter)
                                }
                            }
                        }
                    }
                }
                if not origin.is_empty() {
                    ui.Button("Keep reading here", icon: .check, role: .plain) {
                        on press: set(origin, []).then(set(seeking, false))
                    }
                }
            }
        }
    }
    ui.ModalDialog(
        title: if noting { "Note" } else { "Selected passage" },
        open: not picked.is_empty(),
        primary: if noting { "Save note" } else { "Highlight" },
        primary_enabled: not noting or note_text.text.trim() != "",
        secondary: "Dismiss",
    ) {
        on dismiss: set(picked, []).then(set(noting, false))
        on act_secondary: set(picked, []).then(set(noting, false))
        on act_primary: if noting {
            add_note(b, chapter, picked, pick_color, note_text)
                .then(set(noting, false))
                .then(set(note_text, RichText("")))
                .then(set(picked, []))
        } else {
            highlight(b, chapter, picked, pick_color).then(set(picked, []))
        }
        stack(gap: .group) {
            if not picked.is_empty() {
                text(passage_preview(passage_words(b, chapter, picked)), role: .reading)
            }
            if noting {
                rich_input(bind: note_text, placeholder: "Write a note on the passage")
            } else {
                row(gap: .related, align: .center) {
                    ui.Button("Note", icon: .pencil, icon_only: space.width < 26.0) {
                        on press: set(noting, true)
                    }
                    ui.Button("Copy", icon: .copy, icon_only: space.width < 26.0) {
                        on press: copy_passage(passage_words(b, chapter, picked))
                            .then(set(picked, []))
                    }
                    ui.Button("Bookmark", icon: .bookmark, icon_only: space.width < 26.0) {
                        on press: toggle_bookmark(b, chapter, picked.at(0) ?? 0, picked.at(1) ?? 0)
                            .then(set(picked, []))
                    }
                }
            }
            row(gap: .group, align: .center, padding: .tight) {
                ui.ColorSwatchPicker(
                    swatches: highlight_colours(),
                    columns: 5,
                    selected: highlight_colours().index_of(pick_color) ?? -1,
                    label: if noting { "Note colour" } else { "Highlight colour" },
                ) {
                    on change(i): set(pick_color, highlighter_at(i))
                }
                ui.Button(
                    "Custom colour",
                    icon: .palette,
                    icon_only: true,
                    role: if custom_colour { .primary } else { .plain },
                ) {
                    on press: set(custom_colour, not custom_colour)
                }
            }
            if custom_colour {
                ui.ColorPicker(
                    bind: pick_color,
                    label: if noting { "Note colour" } else { "Highlight colour" },
                )
            }
        }
    }
    reader_settings_panel(lib, show_settings, b, chapter, block_here, character)
    annotations_panel(b, marks_filter, chapter, reveal, origin, departure, show_marks)
    if not filing.is_empty() {
        collection_picker(lib, [b], filing)
    }
    if let target = details {
        book_details(
            target,
            details,
            original,
            edit_title,
            edit_author,
            edit_subject,
            edit_language,
        )
    }
}

// Compare with the fields as opened. A change from another window should
// neither enable Save nor be overwritten when the reader edits another field.
fn book_facts(b: Book) -> List<Text> {
    [b.title, b.author, b.subject, b.language]
}

fn edited_field(draft: Text, initial: Option<Text>) -> Option<Text> {
    if draft.trim() == (initial ?? "").trim() { .none } else { .some(draft.trim()) }
}

template view detail_field(label: Text, draft: State<Text>, hint: Text, first: Bool) {
    row(gap: .related, align: .center) {
        stack(min: 5rem, max: 5rem) {
            text(label, role: .label)
        }
        ui.TextInput(bind: draft, name: label, placeholder: hint, autofocus: first, fill)
    }
}

template view book_details(
    b: Book,
    details: State<Option<Book>>,
    original: List<Text>,
    edit_title: State<Text>,
    edit_author: State<Text>,
    edit_subject: State<Text>,
    edit_language: State<Text>,
) {
    state replacement: Option<File> = .none
    state removed: Bool = false
    let preview = match replacement {
        .some(picture) => picture.url,
        .none => if removed { "" } else { b.cover },
    }
    let title = edited_field(edit_title, original.at(0))
    let author = edited_field(edit_author, original.at(1))
    let subject = edited_field(edit_subject, original.at(2))
    let language = edited_field(edit_language, original.at(3))
    let changed = title != .none
        or author != .none
        or subject != .none
        or language != .none
        or preview != b.cover
    ui.ModalDialog(
        title: "Book details",
        open: true,
        primary: "Save",
        secondary: "Cancel",
        primary_enabled: changed and edit_title.trim() != "" and edit_language.trim() != "",
    ) {
        stack(gap: .related) {
            row(gap: .related, align: .center) {
                let cover_title = title ?? b.title
                let cover_author = display_author(author ?? b.author)
                stack(min: 5rem, max: 5rem) {
                    ui.Image(
                        src: preview,
                        alt: if preview == "" {
                            "{cover_title} · {cover_author}"
                        } else { cover_title },
                        jacket_title: cover_title,
                        jacket_author: cover_author,
                        fit: .contain,
                        max: 5rem,
                    )
                }
                stack(gap: .related, fill) {
                    text(passage_preview(cover_title), role: .label)
                    ui.Button("Choose a cover", icon: .image) {
                        on press: {
                            let picked = file.choose(accept: ["image/*"])
                            set(replacement, if picked == .none { replacement } else { picked })
                                .then(
                                    set(removed, removed and picked == .none),
                                )
                        }
                    }
                    if preview != "" {
                        ui.Button("Remove cover", icon: .trash_2, role: .plain) {
                            on press: set(replacement, .none).then(set(removed, true))
                        }
                    }
                }
            }
            detail_field("Title", edit_title, "", true)
            detail_field("Author", edit_author, "", false)
            detail_field("Subject", edit_subject, "", false)
            detail_field("Language", edit_language, "en, de, fr…", false)
        }
        on act_primary: save_details(b, title, author, subject, language, replacement, removed)
            .then(set(replacement, .none))
            .then(set(removed, false))
            .then(set(details, .none))
        on act_secondary: set(replacement, .none)
            .then(set(removed, false))
            .then(set(details, .none))
        on dismiss: set(replacement, .none).then(set(removed, false)).then(set(details, .none))
    }
}

template view annotation_commands(
    b: Book,
    m: Mark,
    editing: State<Text>,
    replying: State<Bool>,
    draft: State<RichText>,
    original: State<RichText>,
    colouring: State<Bool>,
) {
    if m.kind == "comment" {
        ui.MenuItem("Copy comment", icon: .copy) {
            on choose: copy_passage(m.text.text)
        }
    } else {
        ui.MenuItem("Copy passage", icon: .copy) {
            on choose: copy_passage(m.excerpt)
        }
    }
    if m.kind != "bookmark" and created(m)?.owner == invoker {
        ui.MenuItem(
            if m.kind == "comment" {
                "Edit comment"
            } else if m.kind == "highlight" { "Add note" } else { "Edit note" },
            icon: .pencil,
        ) {
            on choose: set(original, m.text)
                .then(set(draft, m.text))
                .then(set(replying, false))
                .then(set(editing, m.id))
        }
    }
    if m.kind == "highlight" or m.kind == "note" {
        ui.MenuItem("Change colour", icon: .palette) {
            on choose: set(colouring, not colouring)
        }
        ui.MenuItem("Comment", icon: .message_square) {
            on choose: set(draft, RichText("")).then(set(replying, true)).then(set(editing, m.id))
        }
    }
    ui.MenuSeparator()
    ui.MenuItem("Delete", icon: .trash_2, destructive: true) {
        on choose: delete_mark(b, m)
    }
}

/// A saved passage and the actions available to its reader.
view mark_line(
    b: Book,
    m: Mark,
    replies: List<Mark>,
    editing: State<Text>,
    replying: State<Bool>,
    draft: State<RichText>,
    original: State<RichText>,
    chapter: State<Int>,
    reveal: State<List<Int>>,
    origin: State<List<Int>>,
    departure: List<Int>,
    show_marks: State<Bool>,
) {
    state colouring: Bool = false
    let name = b.chapters.at(m.chapter)?.title ?? ""
    let location = if name == "" { "Chapter {m.chapter + 1}" } else { name }
    stack(gap: .tight) {
        stack(gap: .none) {
            ui.ListRow(
                item: m,
                title: m.excerpt,
                wrap_title: true,
                secondary: if m.kind == "note" { "Note · {location}" } else { location },
                swatch: if m.kind == "bookmark" { .none } else { .some(m.color) },
                icon: if m.kind == "bookmark" {
                    .bookmark
                } else if m.kind == "note" { .pencil } else { .highlighter },
                description: if m.kind == "bookmark" {
                    "Bookmark · {location}"
                } else if m.kind == "note" {
                    "Note · {location}"
                } else { "Highlight · {location}" },
            ) {
                on activate: set(origin, departure)
                    .then(set(show_marks, false))
                    .then(set(chapter, m.chapter))
                    .then(set(reveal, [m.block, m.start]))
                    .then(show_passage(b, m.chapter, m.block, m.start))
                trailing: {
                    ui.MenuButton(
                        "Annotation options",
                        icon: .ellipsis,
                        icon_only: true,
                        role: .plain,
                    ) {
                        annotation_commands(b, m, editing, replying, draft, original, colouring)
                    }
                }
            }
            ui.ContextMenu {
                annotation_commands(b, m, editing, replying, draft, original, colouring)
            }
        }
        if colouring {
            ui.ColorSwatchPicker(
                swatches: highlight_colours(),
                columns: 5,
                selected: highlight_colours().index_of(m.color) ?? -1,
                label: if m.kind == "note" { "Note colour" } else { "Highlight colour" },
            ) {
                on change(i): choose_highlighter(b, m, i).then(set(colouring, false))
            }
        }
        if m.kind != "bookmark" {
            let comments = replies.filter(x -> x.on == m.id)
            let thread = if m.kind == "note" { [m] + comments } else { comments }
            for c in thread {
                let made = created(c)
                stack(gap: .none) {
                    row(gap: .related, align: .start) {
                        avatar(made?.who)
                        stack(gap: .tight, fill: 1.0) {
                            if let who = made?.who {
                                text(who.name() ?? phrase("tilolang-unnamed-member"), role: .label)
                            }
                            if let at = made?.at {
                                ui.Time(at, role: .caption, secondary: true)
                            }
                            text(c.text.text)
                        }
                        if c.kind == "comment" {
                            ui.MenuButton(
                                "Comment options",
                                icon: .ellipsis,
                                icon_only: true,
                                role: .plain,
                            ) {
                                annotation_commands(
                                    b,
                                    c,
                                    editing,
                                    replying,
                                    draft,
                                    original,
                                    colouring,
                                )
                            }
                        }
                    }
                    ui.ContextMenu {
                        annotation_commands(b, c, editing, replying, draft, original, colouring)
                    }
                }
            }
        }
    }
}

/// A chapter's own page, for a search that found a passage in it: its words, and the way into
/// the book it belongs to.
view chapter_page(c: Chapter) {
    let lib = root Library
    state find: Text = "" kept
    state find_start: List<Int> = [] kept
    state hit: Int = 0 kept
    state counts: List<Int> = [] kept
    state found: List<Int> = [] kept
    state place: Float = 0.0 kept
    state reveal: List<Int> = [] kept
    state visible: List<Int> = [] kept
    state origin: List<Int> = [] kept
    state section: Int = 0 kept
    let location = if reveal.is_empty() { visible } else { reveal }
    let start = if find_start.is_empty() { visible } else { find_start }
    let chapter = match c.book {
        .some(b) => b.chapters.index_of(c) ?? 0,
        .none => 0,
    }
    ui.NavShell(content_kind: .reading, title: c.title, title_short: "Ch {chapter + 1}") {
        on search(words: Text): {
            let totals = count_matches([c], words)
            let first = first_hit([c], words, totals, 0, start.at(0) ?? 0, start.at(1) ?? 0)
            let target = match_at([c], words, totals, first)
            set(find_start, if words.trim() == "" { [] } else { start })
                .then(set(find, words))
                .then(set(counts, totals))
                .then(set(hit, first))
                .then(set(found, target))
                .then(set(reveal, target.take(2)))
        }
        actions: {
            ui.SearchButton()
        }
        content: {
            stack(fill, gap: .none, padding: .none) {
                if find.trim() != "" {
                    find_line([c], find, counts, section, found, hit, reveal, origin, start)
                }
                ui.Reading(
                    value: c.body,
                    scale: reading_scale(lib, invoker),
                    spacing: my_line_spacing(lib, invoker),
                    justified: my_justified(lib, invoker),
                    face: my_face(lib, invoker),
                    language: match c.book {
                        .some(b) => b.language,
                        .none => "",
                    },
                    mode: "continuous",
                    flush: true,
                    margin: my_margin(lib, invoker),
                    paper: paper_of(lib, invoker),
                    ink: ink_of(lib, invoker),
                    place: place,
                    reveal: reveal.at(0),
                    reveal_character: reveal.at(1),
                    active_match: found.take(3),
                    highlights: match c.book {
                        .some(b) => passage_bands(b.marks.filter(m -> m.chapter == chapter)),
                        .none => [],
                    },
                    fill,
                ) {
                    on moved(p: Float): set(
                            origin,
                            if origin.is_empty()
                                and not found.is_empty()
                                and reveal == found.take(2) {
                                find_start
                            } else { origin },
                        )
                        .then(set(place, p))
                        .then(set(reveal, []))
                    on showing(seeing: List<Int>): set(visible, seeing.take(2))
                }
                if c.book != .none or not origin.is_empty() {
                    row(align: .center, gap: .related, padding: .related) {
                        spacer()
                        if not origin.is_empty() {
                            ui.Button(
                                "Return to passage",
                                icon: .undo_2,
                                icon_only: true,
                                role: .plain,
                            ) {
                                on press: set(reveal, origin).then(set(origin, []))
                            }
                        }
                        if let b = c.book {
                            let label = "Read in {b.title}"
                            ui.Button(
                                if label.len().to_float() > space.width - 6.0 {
                                    "Open book"
                                } else { label },
                                description: label,
                                icon: .book_open,
                                role: .plain,
                            ) {
                                on press: show_passage(
                                        b,
                                        chapter,
                                        location.at(0) ?? 0,
                                        location.at(1) ?? 0,
                                    )
                                    .then(open(b))
                            }
                        }
                        spacer()
                    }
                }
            }
        }
    }
}

/// A mark's own page: the passage, what it says, the comments on it, and the way into the book.
view mark_page(m: Mark) {
    let lib = root Library
    ui.Scroll(fill_height: true) {
        page {
            stack(gap: .group) {
                text(m.excerpt, role: .title)
                if m.kind == "bookmark" {
                    text("A bookmark", role: .caption, secondary: true)
                } else {
                    text(m.text.text, role: .reading)
                }
                text("Chapter {m.chapter + 1}", role: .caption, secondary: true)
                if let b = m.book {
                    ui.Button("Show it in {b.title}", icon: .file_text) {
                        on press: show_passage(b, m.chapter, m.block, m.start).then(open(b))
                    }
                }
            }
        }
    }
}

/// A book as a row: what it is, who wrote it, and how far the person is.
view book_row(b: Book) {
    let progress = my_progress(b, invoker)
    let starred = b.favorites.any(w -> w == invoker)
    ui.ListRow(
        item: b,
        title: b.title,
        secondary: reading_line(b, progress),
        picture: b.cover,
        aspect: .portrait,
        mark: if starred { .star },
        mark_label: "Favorite",
        value: progress_of(b, progress, true),
    )
}

view shelf_row(b: Book) {
    let starred = b.favorites.any(w -> w == invoker)
    let stored = archived(b, invoker)
    let star_label = if starred { "Unfavorite" } else { "Favorite" }
    let archive_label = if stored { "Restore" } else { "Archive" }
    book_row(b)
    // Both gestures change this reader's shelf only. Set the intended state
    // explicitly so a concurrent change cannot reverse the person's choice.
    ui.Swipe {
        leading: {
            ui.SwipeAction(star_label, icon: if starred { .star_off } else { .star }) {
                on swipe: favorite_books([b], not starred)
            }
        }
        trailing: {
            ui.SwipeAction(archive_label, icon: if stored { .undo_2 } else { .archive }) {
                on swipe: archive_books([b], not stored)
            }
        }
    }
    ui.HoverToolbar {
        ui.Button(star_label, icon: if starred { .star_off } else { .star }, icon_only: true) {
            on press: favorite_books([b], not starred)
        }
        ui.Button(archive_label, icon: if stored { .undo_2 } else { .archive }, icon_only: true) {
            on press: archive_books([b], not stored)
        }
    }
}

/// A mark as a row: the passage, and what it says.
view mark_row(m: Mark) {
    ui.ListRow(
        item: m,
        title: m.excerpt,
        secondary: if m.text.text == "" { "Chapter {m.chapter + 1}" } else { m.text.text },
        icon: if m.kind == "bookmark" {
            .bookmark
        } else if m.kind == "highlight" { .highlighter } else { .pencil },
    )
}

view bookshelf(lib: Library) {
    state scope: Text = ""
    let books = shelf(lib, invoker, scope)
    stack(fill, gap: .related) {
        row(wrap: true, gap: .tight) {
            ui.Chip("All books", selected: scope == "") {
                on press: set(scope, "")
            }
            ui.Chip("Reading", selected: scope == "reading") {
                on press: set(scope, "reading")
            }
            ui.Chip("Unread", selected: scope == "unread") {
                on press: set(scope, "unread")
            }
            ui.Chip("Favorites", selected: scope == "favorites") {
                on press: set(scope, "favorites")
            }
            ui.Chip("Finished", selected: scope == "finished") {
                on press: set(scope, "finished")
            }
            ui.Chip("My archive", selected: scope == "archive") {
                on press: set(scope, "archive")
            }
        }
        if books.is_empty() {
            ui.EmptyState("No books here", icon: .book_open)
        } else {
            ui.VirtualList(in_column: true, open_on_press: true) {
                on activate(b: Book): open(b)
                for b in books {
                    ui.ListItem(item: b) {
                        shelf_row(b)
                    }
                }
            }
        }
    }
}
