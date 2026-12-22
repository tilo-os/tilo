app so.tilo.photos "Photos" (
    icon: .image,
    category: .graphics,
    tagline: "Your photos, together",
    keywords: ["photo", "photos", "picture", "pictures", "image", "images", "album", "albums", "favorites", "gallery", "camera roll", "foto", "fotos", "bild", "bilder", "alben", "favoriten", "photo library", "jpeg", "png", "google photos", "apple photos", "image viewer", "shotwell", "gwenview", "eye of gnome", "eog", "loupe", "windows photos", "galerie", "fotoalbum", "bildergalerie", "aufnahmen", "lichtbilder", "fotobibliothek"],
)

use so.tilo.vision as vision

op "import"

/// A photo in the library: its name, the address of its picture, and what the library knows of
/// it. The address names the bytes in the workspace's content store, so every member of the
/// workspace reads the same picture wherever the library reached them.
type Photo (untitled: "Photo") {
    name: Text
    /// Where the picture's bytes are: an address `tilo-blob://<reference>` the window's pictures
    /// read from the content store. Empty where the record names no picture at all.
    picture: Text = ""
    /// The small preview the grid draws, so a library of thousands opens cheaply. Empty where no
    /// preview was made and the grid draws the picture itself.
    thumb: Text = ""
    /// The picture the device drew from the person's edits: the part they kept, then the turns
    /// they made. Empty where they changed nothing; the photograph itself is never written.
    edited: Text = ""
    /// A small rendering of the current edit. Keep the imported preview intact
    /// so resetting the edit works even when the original is on another device.
    edited_thumb: Text = ""
    /// The quarter turns clockwise the person made.
    rotation: Int = 0
    /// The part of the photograph they kept, as fractions of the upright picture: its left, top,
    /// width and height. Empty where they kept the whole of it.
    crop: List<Float>
    /// How this device stands on the picture's bytes: empty before anything looked, `here` when
    /// it holds them, `waiting` while they are still arriving from another device, and
    /// `unreadable` when what it holds is no picture this device opens.
    picture_state: Text = ""
    favorite: Bool = false
    /// When the photo was taken, as the camera wrote it: kept as words until something needs
    /// to read a time from them.
    captured_at: Text = ""
    /// The folder it came in from, where the library knows one.
    folder: Text = ""
    tags: Set<Text>
    people: Set<Text>
    /// The place the photo was taken, as words a person set.
    location: Text = ""
    /// The coordinates that place names: nought where none is set.
    latitude: Float = 0.0
    longitude: Float = 0.0
    /// What the picture shows, as a person or an analysis wrote it.
    description: Text = ""
    /// The words in the picture, as this device read them: a sign, a page, a shopfront. Search
    /// finds the photo by them.
    recognized: Text = ""
    /// Objects and pets the picture shows, named.
    objects: Set<Text>
    pets: Set<Text>

    search {
        filter favorite (icon: .star)
        filter tags
        filter people
    }
}

/// A collection of photos a person named: its photos, by the ids they have in the library.
type Album (untitled: "Album") {
    name: Text
    photos: Set<Text>
}

/// A person the library knows: their name and the photos they are on, by id. The vision service
/// proposes groups of faces; people name them, merge them and take photos off them here.
type Person (untitled: "Person") {
    name: Text
    photos: Set<Text>
}

/// One face the device found, and the photos it is in. A face has no name until the person who
/// scanned gives it one, so it is that person's alone (`readers: author`) until then; approving a
/// name sends it to the workspace, and from that moment everyone in it reads it.
type Suggestion (readers: author until sent) {
    /// The person's name, empty while the suggestion has none.
    name: Text
    /// The photos this face is in, by their ids in the library.
    photos: Set<Text>
    /// Whether a name was approved: a sent suggestion is the workspace's, not only its author's.
    sent: Bool = false
    /// Set aside for now: the face is kept, out of the list, until the person asks to see the
    /// ones they hid. A scan never offers it twice, since the photos are still its own.
    hidden: Bool = false
}

/// What an edit does to one field of every selected photo: keeps what each photo has, takes it
/// off all of them, gives them all one value, or adds or takes off names (tags, people).
enum Change {
    /// Each photo keeps the value it has.
    keep
    /// The value is taken off every photo.
    clear
    /// Every photo is given the same value.
    set
    /// Every photo gains these names; what it already has stays.
    add
    /// These names are taken off every photo; what it keeps stays.
    remove
}

/// The workspace's photo library: every photo, the albums people made of them, and the people
/// the photos show.
type Library {
    photos: Collection<Photo>
    albums: Collection<Album>
    people: Collection<Person>
    /// Faces the image model found and nobody has named yet: each is its scanner's alone until
    /// they approve a name, which sends it to the workspace.
    suggestions: Collection<Suggestion>
    /// The language the device reads the words in a picture in, as the reader names it
    /// (`eng`, `deu`): "Read the text" uses it, so a library of German signs is found by its
    /// words.
    text_language: Text = "eng"
    /// The last folder import: how many files it looked at, how many became photos, and what it
    /// could not read, so a person knows what arrived and what did not.
    import_found: Int = 0
    import_done: Int = 0
    import_issues: List<Text>
    /// The import running on this device, by its job: the window reads how far it has got from the
    /// job's record, and the import's `done:` brings what it read into the library.
    import_job: Text = ""
    /// Whether the last import was stopped before it read everything.
    import_stopped: Bool = false
    /// The pictures the last import could not read where trying again could help.
    unread: Collection<Unread>
    /// Each person's face scan: their own alone, so one person's switch and progress are never
    /// another's.
    face_scans: Collection<FaceScan>
    /// What the last thing the library did has to say to the person: an album saved, a change
    /// another member made first. Empty where there is nothing to say.
    notice: Text = ""
    /// The album a person is choosing photos for, each their own until they save it.
    album_drafts: Collection<AlbumDraft>
}

/// An album a person is choosing photos for: its name and the photos chosen so far. The album
/// itself changes only when they save the draft, and until then the draft is theirs alone, so
/// nobody else watches a half-typed name or a half-made choice.
type AlbumDraft (readers: author) {
    /// The album the draft is of, and empty for one it will start.
    album: Text = ""
    name: Text = ""
    photos: List<Text>
}

/// Whether the person has a draft open that the place `place` shows: the library, the albums
/// place a draft is started from, or the album the draft is of.
fn drafting(lib: Library, place: Text) -> Bool {
    match lib.album_drafts.first() {
        .some(d) => place == "library" or place == "albums" or place == d.album,
        .none => false,
    }
}

/// A picture an import could not read: what it is called, where its bytes are, where it stood in
/// what the person chose, and why.
type Unread {
    name: Text
    picture: Text
    path: Text
    why: Text
    retry: Bool
}

/// One picture an import hands the device to read.
type ChosenPicture {
    name: Text
    url: Text
    path: Text
}

/// What an import asks of the device: the pictures to read, or the folder the person chose for
/// the device to walk.
type ImportAsk {
    files: List<ChosenPicture>
    /// The folder the person chose, by the reference their choice answers: the device walks what
    /// it holds itself, so a folder of thousands of pictures never reaches the window.
    folder: Text = ""
}

/// A picture the device read: what the library keeps of it.
type ReadPicture {
    name: Text
    picture: Text
    thumb: Text
    folder: Text
    captured_at: Text
    latitude: Float
    longitude: Float
}

/// An import's record, as its job says it: `running`, `done` or `stopped`, how many pictures it
/// has of how many, and, once it ends, what it read and what it could not.
type ImportRecord {
    state: Text
    found: Int
    done: Int
    /// The pictures it has read so far, of any move: the library's progress is these, never a
    /// sum of the batches it was handed.
    read: Int = 0
    photos: List<ReadPicture>
    issues: List<Unread>
    /// The folder the import walked, when it walked one; empty for the pictures chosen alone.
    folder: Text = ""
    /// What the walk left in the folder: files of another kind, files it could not read, and
    /// files larger than the device keeps one, so a folder of nothing the person can see says
    /// what it held.
    skipped: Int = 0
    unreadable: Int = 0
    too_large: Int = 0
}

/// One person's face scan on this library: whether they let the device look for faces in the
/// photos, whether a scan runs or is paused, and the photos it has read, so it goes on with the
/// next ones. Faces are personal data: this is its person's alone.
type FaceScan (readers: author) {
    /// Whether this device may look for faces at all: off until the person turns it on.
    on: Bool = false
    /// `running`, `paused`, or empty when no scan is under way.
    state: Text = ""
    /// The photos the scan has read, by id.
    scanned: Set<Text>
}

root library: Library

default view library for Library

default view photo for Photo

default view person for Person

row view person_row for Person

row view photo_row for Photo

place view photos for Library

/// Imports a photograph the person picks: the library keeps the address of its bytes, the name it
/// came in with, what its own container says of it (when and where it was taken) and a small
/// preview the grid draws. A picture whose bytes the window already holds reads at once.
primary action import_photo(lib: Library, file: File) -> Photo uses image (
    icon: .image,
    did: "added a photo",
    opens: ["image/png", "image/jpeg", "image/webp", .png, .jpg, .jpeg, .webp],
) {
    let photo = absorb_picture(lib, file)
    lib.import_found = 1
    lib.import_done = 1
    lib.import_issues = []
    photo
}

/// Adds the picture a file holds to the library: the photo the same picture already made, brought
/// up to what the file says now, or a new one. What the person set on a photo — its place, its
/// tags — is theirs, so reading the file again never overwrites it.
action absorb_picture(lib: Library, file: File) -> Photo uses image {
    let photo = if let held = lib.photos.find(p -> p.picture == file.url) {
        held
    } else {
        lib.photos.insert(
            Photo(name: base_name(file.name), picture: file.url, folder: folder_name(file.path)),
        )
    }
    if photo.folder == "" {
        photo.folder = folder_name(file.path)
    }
    if let info = file.image_info() {
        if photo.captured_at == "" {
            if let when = info.captured_at {
                photo.captured_at = when
            }
        }
        if photo.latitude == 0.0 and photo.longitude == 0.0 {
            if let north = info.latitude {
                photo.latitude = north
            }
            if let east = info.longitude {
                photo.longitude = east
            }
        }
    }
    if let small = file.thumbnail(512) {
        photo.thumb = small.url
    }
    // The person chose this file, so its bytes are on this device now.
    photo.picture_state = "here"
    photo
}

/// The folder a file came in, where it came in one: the name of the folder above it, and empty for
/// a file the person picked on its own.
fn folder_name(path: Text) -> Text {
    let parts = path.split("/")
    if parts.len() < 2 { "" } else { parts.at(parts.len() - 2) ?? "" }
}

/// Imports a photograph a caller already knows the capture time and place of (the camera's
/// handoff). It opens no file kind of its own: the `opens` action above is what Files and the
/// person's own file system hand a picture to.
action import_photo_meta(
    lib: Library,
    file: File,
    captured_at: Text = "",
    location: Text = "",
) -> Photo uses image (icon: .image, did: "added a photo") {
    let photo = absorb_picture(lib, file)
    if captured_at != "" {
        photo.captured_at = captured_at
    }
    if location != "" {
        photo.location = location
    }
    lib.import_found = 1
    lib.import_done = 1
    lib.import_issues = []
    photo
}

/// Imports a photograph the Camera took, whose bytes are already on this device: the capture it
/// hands over as a file, under the name it was taken with. The picture is the camera's; the
/// library keeps its address, what the name says it is, and the time the capture carries.
action import_camera_media(lib: Library, file: File, name: Text) -> Photo uses image (
    icon: .image,
    label: "Import from Camera",
    did: "added a photo",
) {
    let photo = absorb_picture(lib, file)
    if name.trim() != "" {
        photo.name = name.trim()
    }
    lib.import_found = 1
    lib.import_done = 1
    lib.import_issues = []
    photo
}

/// The file's own name, without the folders it came in.
fn base_name(path: Text) -> Text {
    path.split("/").last() ?? path
}

/// Imports the pictures a person drops on the window, as a job on this device: it reads each
/// picture, when and where it was taken and its preview, saying how far it has got as it goes,
/// and can be stopped. A file that is no picture is left alone and said so. Picking the same
/// picture again brings what it says to the photo already there, rather than a second copy.
action import_folder(lib: Library, files: List<File>) uses image (
    icon: .folder,
    label: "Import folder",
    did: "imported photos",
) {
    let pictures = files.filter(f -> f.media.starts_with("image/"))
    let chosen = pictures.map(f -> ChosenPicture(name: f.name, url: f.url, path: f.path))
    start_import(lib, json.encode(ImportAsk(files: chosen)), files.len())
    lib.import_issues = files
        .filter(f -> not f.media.starts_with("image/"))
        .map(f -> "{base_name(f.name)} is not a picture")
}

/// Imports the pictures in the folder the person chose: the device walks the folder through
/// their choice on its own thread, so a folder of any size imports with progress and can be
/// stopped without holding the window.
action import_folder_at(lib: Library, folder: Text) uses image (
    icon: .folder,
    label: "Import folder",
    did: "imported photos",
) {
    start_import(lib, json.encode(ImportAsk(files: [], folder: folder)), 0)
}

/// What came of the person choosing a picture or a folder: a chooser that refused is kept as the
/// last import's problem, so the window says why nothing arrived instead of nothing happening at
/// all. A person who closed the chooser without choosing asked for nothing, and is told nothing.
action chooser_answered(lib: Library, chosen: host.Chosen) (icon: .triangle_alert) {
    if chosen.refused != "" {
        lib.import_job = ""
        lib.import_found = 0
        lib.import_issues = [chosen.refused]
    }
}

/// Starts the device reading what `ask` names, stopping an import still under way first. As it
/// moves, `imported_batch` brings the pictures it has read so far; `imported` ends it, as the
/// one who started it.
action start_import(lib: Library, ask: Text, found: Int) {
    if lib.import_job != "" { engine.cancel(lib.import_job) }
    lib.import_found = found
    lib.import_done = 0
    lib.import_issues = []
    lib.import_stopped = false
    match engine.start(
        "import",
        ask,
        done: j -> imported(lib, j),
        progress: j -> imported_batch(lib, j),
    ) {
        .err(why) => {
            lib.import_job = ""
            lib.import_issues = ["The import could not start: {why}"]
        }
        .ok(job) => {
            lib.import_job = job
        }
    }
}

/// The pictures an import read, in the library: each becomes a photo, or brings what it says to
/// the photo the same picture already made. What the person set on a photo (its time, its place)
/// is theirs, so reading it again never overwrites it.
action add_photos(lib: Library, photos: List<ReadPicture>) {
    for read in photos {
        let photo = if let held = lib.photos.find(p -> p.picture == read.picture) {
            held
        } else {
            lib.photos.insert(Photo(name: read.name, picture: read.picture, folder: read.folder))
        }
        if photo.folder == "" {
            photo.folder = read.folder
        }
        if read.thumb != "" {
            photo.thumb = read.thumb
        }
        // The device read these bytes from its own store: here they are.
        photo.picture_state = "here"
        if photo.captured_at == "" {
            photo.captured_at = read.captured_at
        }
        if photo.latitude == 0.0 and photo.longitude == 0.0 {
            photo.latitude = read.latitude
            photo.longitude = read.longitude
        }
    }
}

/// A move of the import under way: the pictures it has read since the last, and how far it has
/// got, brought into the library as they come so a folder of thousands fills as it is read.
action imported_batch(lib: Library, j: host.Job) (did: "added photos") {
    match json.decode<ImportRecord>(j.detail) {
        .err(why) => {
            lib.import_issues = [why]
            lib.import_job = ""
        }
        .ok(record) => {
            add_photos(lib, record.photos)
            lib.import_done = record.read
            if record.folder != "" {
                lib.import_found = record.found
            }
        }
    }
}

/// An import's end: what it read is already in the library, and what it could not read is kept
/// to try again. A folder it walked that held no picture says what it left instead.
action imported(lib: Library, j: host.Job) (did: "added photos") {
    match json.decode<ImportRecord>(j.detail) {
        .err(why) => {
            lib.import_issues = [why]
            lib.import_job = ""
        }
        .ok(record) => {
            add_photos(lib, record.photos)
            for u in lib.unread {
                lib.unread.remove(u)
            }
            for issue in record.issues.filter(i -> i.retry) {
                lib.unread.insert(issue)
            }
            lib.import_done = record.read
            if record.folder != "" {
                lib.import_found = record.found
            }
            lib.import_issues = [lib.import_issues, record.issues.map(i -> "{i.name}: {i.why}")]
                .flat_map(x -> x)
            if record.found == 0 and record.folder != "" and lib.import_issues.is_empty() {
                lib.import_issues = skipped_message(record)
            }
            lib.import_stopped = record.state == "stopped"
            if j.id == lib.import_job {
                lib.import_job = ""
            }
        }
    }
}

/// Why a folder the person chose became no photo: what it held that the import left.
fn skipped_message(record: ImportRecord) -> List<Text> {
    let too_large = if record.too_large > 0 { ", {record.too_large} too large" } else { "" }
    return [
        "No pictures in {base_name(record.folder)}: {record.skipped} skipped, {record.unreadable} unreadable{too_large}",
    ]
}

/// Stops the import under way: it ends after the picture it is reading, and what it read so far
/// joins the library.
action stop_import(lib: Library) (icon: .square, label: "Stop importing") {
    require lib.import_job != "" "No import is under way"
    engine.cancel(lib.import_job)
}

/// Tries again the pictures the last import could not read where trying again could help.
action retry_import(lib: Library) (icon: .refresh, label: "Try again") {
    require not lib.unread.is_empty() "Every picture of the last import was read"
    let chosen = lib.unread.map(u -> ChosenPicture(name: u.name, url: u.picture, path: u.path))
    start_import(lib, json.encode(ImportAsk(files: chosen)), chosen.len())
}

/// Reads the photos of a folder again, or of the whole library when no folder is named: their
/// previews, and when and where they were taken where nobody set it.
action reindex(lib: Library, folder: Text = "") (icon: .refresh, label: "Refresh folder") {
    require not lib.photos
        .filter(p -> p.picture != "" and (folder == "" or p.folder == folder))
        .is_empty() "No photos to read again"
    let held = lib.photos.filter(p -> p.picture != "" and (folder == "" or p.folder == folder))
    let chosen = held.map(
        p -> ChosenPicture(
            name: p.name,
            url: p.picture,
            path: if p.folder == "" { p.name } else { "{p.folder}/{p.name}" },
        ),
    )
    start_import(lib, json.encode(ImportAsk(files: chosen)), chosen.len())
}

/// Reads one photo's own file again: when and where it was taken, where nobody set them, and its
/// preview. What the person set on the photo is theirs, so reading the file again never overwrites
/// it; a capture time fills an empty one and coordinates fill a place with none.
action refresh_imported_metadata(lib: Library, p: Photo) uses image (
    icon: .refresh,
    label: "Read from file again",
) {
    require p.picture != "" "This photo names no picture to read"
    require File.at(p.name, p.picture).here() "The picture is not on this device yet"
    let file = File.at(p.name, p.picture)
    match file.image_info() {
        .some(info) => {
            if p.captured_at == "" {
                if let when = info.captured_at {
                    p.captured_at = when
                }
            }
            if p.latitude == 0.0 and p.longitude == 0.0 {
                if let north = info.latitude {
                    p.latitude = north
                }
                if let east = info.longitude {
                    p.longitude = east
                }
            }
            lib.notice = ""
        }
        .none => {
            lib.notice = "The file is no picture this device can read"
        }
    }
    if let small = file.thumbnail(512) {
        p.thumb = small.url
    }
}

/// Takes the last import's report off the window.
action dismiss_import(lib: Library) (icon: .x, label: "Dismiss the import report") {
    lib.import_found = 0
    lib.import_done = 0
    lib.import_issues = []
    lib.import_stopped = false
}

/// Looks at where this device stands on a photo's picture: whether it holds the bytes yet, and
/// whether what it holds is a picture it opens. A record reaches this device from another one
/// before its picture's bytes do, so a photo says the picture is still arriving instead of
/// drawing nothing; the window looks again while it waits.
action check_picture(p: Photo) uses image {
    let state = if p.picture == "" {
        "unreadable"
    } else if not File.at(p.name, p.picture).here() {
        "waiting"
    } else {
        match File.at(p.name, p.picture).image_info() {
            .some(_) => "here",
            .none => "unreadable",
        }
    }
    if p.picture_state != state {
        p.picture_state = state
    }
}

/// Marks a photo as a favorite, or takes that back.
action toggle_favorite(p: Photo, favorite: Bool = not p.favorite) (icon: .star, group: "Favorite") {
    p.favorite = favorite
}

/// Turns the photograph a quarter clockwise, as its person sees it.
action rotate_right(p: Photo) uses image (icon: .rotate_cw, label: "Rotate right", group: "Edits") {
    develop(p, if p.rotation >= 3 { 0 } else { p.rotation + 1 }, p.crop)
}

/// Turns the photograph a quarter anticlockwise.
action rotate_left(p: Photo) uses image (icon: .rotate_ccw, label: "Rotate left", group: "Edits") {
    develop(p, if p.rotation == 0 { 3 } else { p.rotation - 1 }, p.crop)
}

/// Puts the photograph back as it came, taking every edit off it.
action reset_edits(p: Photo) uses image (icon: .undo_2, label: "Reset edits", group: "Edits") {
    develop(p, 0, [])
}

/// Records an edit on the photograph and draws it: the device keeps the part the person chose,
/// then turns it, and keeps the result in the content store. Nothing is written over the
/// photograph, so every edit can be taken back and the person can see the picture as it came
/// beside the one they made.
action develop(p: Photo, rotation: Int, crop: List<Float>) uses image {
    if crop.is_empty() and rotation == 0 {
        p.rotation = 0
        p.crop = []
        p.edited = ""
        p.edited_thumb = ""
        return
    }
    let file = File.at(p.name, p.picture)
    // The part they kept, in the upright picture's own fractions, drawn first: a turn after it
    // leaves the crop meaning the same part of the photograph.
    let kept: Option<File> = if crop.is_empty() {
        .some(file)
    } else {
        match file.cropped(
            crop.at(0) ?? 0.0,
            crop.at(1) ?? 0.0,
            crop.at(2) ?? 1.0,
            crop.at(3) ?? 1.0,
        ) {
            .ok(part) => .some(part),
            .err(_) => .none,
        }
    }
    // Publish the crop, rotation and both renderings together. A failed
    // transform leaves the last successful edit visible in every view.
    let result: Option<File> = if let part = kept {
        if rotation == 0 {
            .some(part)
        } else {
            match part.turned(rotation) {
                .ok(turned) => .some(turned),
                .err(_) => .none,
            }
        }
    } else { .none }
    if let edited = result {
        p.rotation = rotation
        p.crop = crop
        p.edited = edited.url
        p.edited_thumb = if let small = edited.thumbnail(512) { small.url } else { "" }
    } else {
        let lib = root Library
        lib.notice = std.say("Could not edit this photo")
    }
}

/// What a picture shows, in a sentence, as the device's image model reads it: the sentence the
/// library's details show and search finds. The work is the device's own, asked of this session
/// on the app's behalf, so the app never runs a model itself.
action describe_photo(lib: Library, p: Photo) (
    icon: .sparkles,
    label: "Describe",
    group: "Details",
) {
    match try vision.describe(vision.image_model, image: shown_picture(p)) {
        .ok(sentence) => {
            p.description = sentence
            lib.notice = ""
        }
        .err(why) => {
            lib.notice = why
        }
    }
}

/// The language the device reads text in, as the languages its reader knows.
fn text_languages() -> List<Text> {
    ["eng", "deu", "fra", "spa", "ita", "por", "nld", "pol", "rus", "tur", "chi_sim", "jpn", "kor"]
}

fn text_language_label(code: Text) -> Text {
    if code == "eng" {
        "English"
    } else if code == "deu" {
        "Deutsch"
    } else if code == "fra" {
        "Français"
    } else if code == "spa" {
        "Español"
    } else if code == "ita" {
        "Italiano"
    } else if code == "por" {
        "Português"
    } else if code == "nld" {
        "Nederlands"
    } else if code == "pol" {
        "Polski"
    } else if code == "rus" {
        "Русский"
    } else if code == "tur" {
        "Türkçe"
    } else if code == "chi_sim" {
        "中文"
    } else if code == "jpn" { "日本語" } else if code == "kor" { "한국어" } else { code }
}

/// The words in the photograph, read on this device in the library's text language and kept with
/// the photo, so the library finds it by what it says. Needs no model: a device without one still
/// reads its text. A caller that names a language reads these words in it, so one photo of a
/// German sign is found by its words while the rest of the library stays English.
action recognize_text(lib: Library, p: Photo, language: Text = "") uses image (
    icon: .scan_line,
    label: "Read the text",
) {
    require language.trim() == ""
        or language.trim().len() <= 16
            and language.trim().split("").all(c -> is_letter(c) or c == "_") "A language is named by one to sixteen letters"
    let read_in = if language.trim() == "" { lib.text_language } else { language.trim().lower() }
    match try vision.ocr(vision.image_model, image: shown_picture(p), language: .some(read_in)) {
        .ok(words) => {
            p.recognized = words
        }
        .err(why) => {
            lib.notice = why
        }
    }
}

/// Sets the language the device reads text in, as its reader names it: `eng` for English, `deu`
/// for German, and the same for the other languages it knows.
action set_text_language(lib: Library, language: Text) (icon: .globe, label: "Text language") {
    require language.trim() != "" and language.trim().len() <= 16 "A language is named by one to sixteen letters"
    require language.trim().lower().split("").all(c -> is_letter(c) or c == "_") "A language's name holds letters only"
    lib.text_language = language.trim().lower()
}

/// Whether a one-letter text is a letter of the alphabet.
fn is_letter(c: Text) -> Bool {
    c != "" and "abcdefghijklmnopqrstuvwxyz".contains(c.lower())
}

/// Copies the photograph to the person's clipboard as a picture, so it pastes into another app;
/// where the device has no clipboard or refuses it, the library says so.
action copy_photo(lib: Library, p: Photo) uses clipboard (icon: .copy, label: "Copy") {
    if shown_picture(p) != "" {
        let copied = clipboard.copy_image(File.at(p.name, shown_picture(p)))
        lib.notice = if copied {
            "The picture is on the clipboard."
        } else {
            "The picture could not be copied to the clipboard."
        }
    }
}

/// What the device's image model finds in a picture, added to what the photo already lists: the
/// objects, and the pets apart from them.
action tag_photo(lib: Library, p: Photo) (icon: .tag, label: "Tags", group: "Details") {
    match try vision.shows(vision.image_model, image: shown_picture(p)) {
        .ok(found) => {
            if p.description == "" {
                p.description = found.description
            }
            for word in found.objects {
                p.objects.add(word)
            }
            for pet in found.pets {
                p.pets.add(pet)
            }
            lib.notice = ""
        }
        .err(why) => {
            lib.notice = why
        }
    }
}

/// What the photograph shows, as the device's model reads it in one go: the sentence search finds
/// it by, the words in it, and the objects and pets it holds. It replaces what the photo said
/// before, so analyzing again after the picture changed says what it shows now.
action analyze_photo(lib: Library, p: Photo) (icon: .sparkles, label: "Analyze", group: "Details") {
    match try vision.shows(vision.image_model, image: shown_picture(p)) {
        .ok(found) => {
            p.description = found.description
            p.recognized = found.text
            for word in found.objects {
                p.objects.add(word)
            }
            for pet in found.pets {
                p.pets.add(pet)
            }
            lib.notice = ""
        }
        .err(why) => {
            lib.notice = why
        }
    }
}

/// Adds what a caller already found in a picture (another device's analysis, an agent's reading)
/// to the photo: the sentence, the words in it, the objects and the pets. Names the photo already
/// lists are kept once, so the same result shared twice says the same.
action merge_analysis(
    lib: Library,
    p: Photo,
    description: Text = "",
    recognized: Text = "",
    objects: List<Text> = [],
    pets: List<Text> = [],
) (icon: .sparkles, label: "Share analysis", group: "Details") {
    if description.trim() != "" {
        p.description = description.trim()
    }
    if recognized.trim() != "" {
        p.recognized = recognized
    }
    for word in objects {
        if word.trim() != "" { p.objects.add(word.trim()) }
    }
    for pet in pets {
        if pet.trim() != "" { p.pets.add(pet.trim()) }
    }
    lib.notice = ""
}

/// Keeps the part of the photograph its person chose: `x`, `y`, `width` and `height` are
/// fractions of the picture as the window shows it, so every member and device reads the crop.
action crop_photo(p: Photo, x: Float, y: Float, width: Float, height: Float) uses image (
    icon: .crop,
    label: "Crop",
    group: "Edits",
) {
    // Keeping the whole picture changes nothing, and a person aiming for it needs no round trip
    // to the device to be told so.
    if width <= 0.0 or height <= 0.0 or width >= 1.0 and height >= 1.0 {
        return
    }
    let chosen = turned_back([x, y, width, height], p.rotation)
    let kept = if p.crop.is_empty() { chosen } else { placed_in(p.crop, chosen) }
    develop(p, p.rotation, kept)
}

/// The part of the upright picture a person chose in the window: the picture there is turned
/// clockwise, so its place is turned back the same number of quarter turns before it is kept.
fn turned_back(rect: List<Float>, quarters: Int) -> List<Float> {
    let x = rect.at(0) ?? 0.0
    let y = rect.at(1) ?? 0.0
    let w = rect.at(2) ?? 1.0
    let h = rect.at(3) ?? 1.0
    let q = if quarters >= 3 { 3 } else if quarters <= 0 { 0 } else { quarters }
    if q == 0 {
        [x, y, w, h]
    } else if q == 1 {
        [y, 1.0 - (x + w), h, w]
    } else if q == 2 { [1.0 - (x + w), 1.0 - (y + h), w, h] } else { [1.0 - (y + h), x, h, w] }
}

/// The part `chosen` of the part `kept` the person already kept: a second crop narrows the first
/// rather than throwing it away, so cropping a turned photograph never loses what they chose.
fn placed_in(kept: List<Float>, chosen: List<Float>) -> List<Float> {
    let left = kept.at(0) ?? 0.0
    let top = kept.at(1) ?? 0.0
    let across = kept.at(2) ?? 1.0
    let down = kept.at(3) ?? 1.0
    [
        left + (chosen.at(0) ?? 0.0) * across,
        top + (chosen.at(1) ?? 0.0) * down,
        (chosen.at(2) ?? 1.0) * across,
        (chosen.at(3) ?? 1.0) * down,
    ]
}

/// The day a capture time names, as a person reads it: the camera's `2026:07:12 18:16:00` and
/// an ISO `2026-07-12T18:16:00Z` both name the day first.
fn capture_day(when: Text) -> Text {
    if when.contains("T") {
        when.split("T").at(0) ?? when
    } else if when.contains(" ") { when.split(" ").at(0) ?? when } else { when }
}

/// The day as a person writes it: `2026-07-12`, never the camera's colons.
fn day_word(day: Text) -> Text {
    day.replace(":", "-")
}

/// Read a full calendar date in the reader's locale. Keep partial dates as entered.
fn capture_label(when: Text) -> Text {
    let day = day_word(capture_day(when))
    if day.len() == 10 {
        if let date = Date.parse(day, near: Time("1970-01-01T00:00:00Z")) {
            if date.iso() == day {
                let year = day.slice(0, 4)
                return std.say("{date}, {year}")
            }
        }
    }
    day
}

/// The picture a window shows for `p`: the person's edited one where they made one, else the
/// photograph as it came.
fn shown_picture(p: Photo) -> Text {
    if p.edited != "" { p.edited } else { p.picture }
}

/// The picture the grid draws for `p`: the small preview where one was made, else the picture.
fn card_picture(p: Photo) -> Text {
    if p.picture == "" {
        return ""
    }
    // A picture whose bytes are still on another device shows the thumbnail this device holds
    // while there is one, and its shape while there is not: never a blank card.
    if p.picture_state == "unreadable" {
        return ""
    }
    if p.edited != "" {
        if p.edited_thumb != "" {
            return p.edited_thumb
        }
        return if p.picture_state == "waiting" { "" } else { p.edited }
    }
    if p.picture_state == "waiting" {
        // The thumbnail stands in while the photograph arrives; without one the card shows
        // its shape and says what it waits for.
        return p.thumb
    }
    if p.thumb != "" { p.thumb } else { p.picture }
}

/// What a card says under a picture this device does not hold: where it stands. A card with no
/// art still says what it waits for or why it cannot open it.
fn card_state(p: Photo) -> List<Text> {
    if p.picture_state == "waiting" {
        [std.say("Arriving from another device")]
    } else if p.picture_state == "unreadable" {
        [std.say("Could not open this photo")]
    } else if p.captured_at != "" {
        [capture_label(p.captured_at)]
    } else if p.favorite { [std.say("Favorite")] } else { [] }
}

/// The photo ids in a list, toggled: the one there is taken out, the one that is not is added.
fn toggled(ids: List<Text>, id: Text) -> List<Text> {
    if ids.contains(id) { ids.filter(x -> x != id) } else { [ids, [id]].flat_map(x -> x) }
}

/// The ids of the photos a place shows: what Select all takes.
fn place_ids(lib: Library, place: Text) -> List<Text> {
    lib.photos.filter(p -> shown(lib, place, p)).map(p -> p.id)
}

/// Marks each named photo a favorite.
action favorite_selected(lib: Library, ids: List<Text>) (icon: .star, label: "Favorite selected") {
    for p in lib.photos {
        if ids.contains(p.id) {
            p.favorite = true
        }
    }
}

/// Takes each named photo out of the library.
destructive action remove_selected(lib: Library, ids: List<Text>) (
    icon: .trash,
    label: "Remove selected",
) {
    for id in ids {
        if let p = lib.photos.find(x -> x.id == id) { lib.photos.remove(p) }
    }
}

/// Puts each named photo in an album.
action add_selected_to_album(a: Album, ids: List<Text>) (icon: .folder, label: "Add to album") {
    for id in ids {
        a.photos.add(id)
    }
}

/// Changes the details of every named photo as one change: a field left `keep` keeps what each
/// photo has, `clear` takes it off all of them, `set` gives them all one value, and tags and
/// people are added or taken off across the selection, so every photo keeps the rest of its own.
/// The selection is names in a list, so a person's selection, an agent's and a program's are the
/// same change, undone at once.
action edit_selected(
    lib: Library,
    ids: List<Text>,
    tags: Change = .keep,
    tag_names: List<Text> = [],
    tags_off: List<Text> = [],
    people: Change = .keep,
    person_names: List<Text> = [],
    people_off: List<Text> = [],
    folder: Change = .keep,
    folder_text: Option<Text> = .none,
    captured_at: Change = .keep,
    captured_text: Option<Text> = .none,
    description: Change = .keep,
    description_text: Option<Text> = .none,
    place: Change = .keep,
    place_name: Option<Text> = .none,
    latitude: Float = 0.0,
    longitude: Float = 0.0,
) (label: "Edit details", did: "changed the details of photos") {
    require tags != .keep
        or not tag_names.is_empty()
        or not tags_off.is_empty()
        or people != .keep
        or not person_names.is_empty()
        or not people_off.is_empty()
        or folder != .keep
        or captured_at != .keep
        or description != .keep
        or place != .keep "Fill in a field to change something"
    let chosen = selected(lib, ids)
    for p in chosen {
        if tags == .clear or tags == .set {
            for held in p.tags.map(t -> t) {
                p.tags.remove(held)
            }
        }
        if tags == .add or tags == .set {
            for name in tag_names {
                if name != "" { p.tags.add(name) }
            }
        }
        if tags == .remove {
            for name in tag_names {
                p.tags.remove(name)
            }
        }
        for name in tags_off {
            p.tags.remove(name)
        }
        if people == .clear or people == .set {
            for held in p.people.map(n -> n) {
                p.people.remove(held)
            }
        }
        if people == .add or people == .set {
            for name in person_names {
                if name != "" { p.people.add(name) }
            }
        }
        if people == .remove {
            for name in person_names {
                p.people.remove(name)
            }
        }
        for name in people_off {
            p.people.remove(name)
        }
        if folder != .keep {
            if folder == .clear {
                p.folder = ""
            } else {
                p.folder = folder_text ?? ""
            }
        }
        if captured_at != .keep {
            if captured_at == .clear {
                p.captured_at = ""
            } else {
                p.captured_at = captured_text ?? ""
            }
        }
        if description != .keep {
            if description == .clear {
                p.description = ""
            } else {
                p.description = description_text ?? ""
            }
        }
        if place == .clear {
            p.location = ""
            p.latitude = 0.0
            p.longitude = 0.0
        } else if place == .set {
            p.location = place_name ?? ""
            p.latitude = latitude
            p.longitude = longitude
        }
    }
    // The people the library knows keep the same photos as the photos name: a person added or
    // taken off here shows on their page too.
    if people == .clear {
        for known in lib.people {
            for id in ids {
                known.photos.remove(id)
            }
        }
    } else if people == .add or people == .set {
        for name in person_names {
            if let known = lib.people.find(x -> x.name == name) {
                for id in ids {
                    known.photos.add(id)
                }
            }
        }
    } else if people == .remove {
        for name in person_names {
            if let known = lib.people.find(x -> x.name == name) {
                for id in ids {
                    known.photos.remove(id)
                }
            }
        }
    }
    for name in people_off {
        if let known = lib.people.find(x -> x.name == name) {
            for id in ids {
                known.photos.remove(id)
            }
        }
    }
}

/// The photos the library keeps under the names in `ids`, in the library's order.
fn selected(lib: Library, ids: List<Text>) -> List<Photo> {
    lib.photos.filter(p -> ids.contains(p.id))
}

/// The one value every photo holds for a field, and none where the photos differ or none is
/// selected: what a batch editor reads to say Mixed.
fn shared_value(values: List<Text>) -> Option<Text> {
    if let first = values.first() {
        if values.all(v -> v == first) { .some(first) } else { .none }
    } else { .none }
}

/// What a field says over the selected photos: the value they all hold, the word for differing
/// values where it differs between them, and the word for an empty one where it is empty.
fn shared_line(values: List<Text>) -> Text {
    if let one = shared_value(values) {
        if one == "" { std.say("Not set") } else { one }
    } else { std.say("Mixed") }
}

/// What a list of names on every photo says over the selection, the same way.
fn shared_names_line(values: List<Text>) -> Text {
    if let one = shared_value(values) {
        if one == "" { std.say("None") } else { one }
    } else { std.say("Mixed") }
}

/// The tags or people on a photo, sorted and read as one line, so two photos agree when they
/// carry the same names.
fn names_of(names: List<Text>) -> Text {
    names.sort_by(n -> n).join(", ")
}

/// The names a person typed in a field, separated by commas: what a batch editor adds or takes
/// off every selected photo.
fn names_from(typed: Text) -> List<Text> {
    typed.split(",").map(n -> n.trim()).filter(n -> n != "")
}

/// Gives a photo a tag.
action tag(p: Photo, t: Text) (icon: .tag, group: "Tags") {
    p.tags.add(t)
}

/// Takes a tag off a photo.
action untag(p: Photo, t: Text) (label: "Untag", group: "Tags") {
    p.tags.remove(t)
}

/// Takes a photo out of the library. The file it came from is not touched.
destructive action remove(lib: Library, p: Photo) (icon: .trash, label: "Remove from library") {
    lib.photos.remove(p)
}

/// Starts an album, and puts the photo it is started from in it.
action new_album(lib: Library, p: Option<Photo>) -> Album (icon: .folder_plus, label: "New album") {
    let made = lib.albums.insert(Album(name: "New album"))
    if let photo = p { made.photos.add(photo.id) }
    made
}

/// Renames an album.
action rename_album(a: Album, to: Text) (icon: .pencil, label: "Rename album") {
    a.name = to
}

/// Deletes an album. Its photos stay in the library.
destructive action remove_album(lib: Library, a: Album) (icon: .trash, label: "Delete album") {
    lib.albums.remove(a)
}

/// Puts a photo in an album, or takes it out of one when it is already in it.
action album_contains_toggle(a: Album, p: Photo) (icon: .folder, label: "Album") {
    if a.photos.contains(p.id) { a.photos.remove(p.id) } else { a.photos.add(p.id) }
}

/// Opens an album draft: the album `id` names as it stands now, or an empty one to start. The
/// person chooses its photos in the library and nothing about the album changes until they save
/// the draft, so a change another member makes meanwhile is reviewed, not overwritten unseen.
action start_album_draft(lib: Library, id: Text) (icon: .pencil, label: "Edit album") {
    if let open = lib.album_drafts.first() { lib.album_drafts.remove(open) }
    let draft = lib.album_drafts.insert(AlbumDraft())
    if let held = lib.albums.find(a -> a.id == id) {
        draft.album = held.id
        draft.name = held.name
        draft.photos = held.photos.map(photo -> photo)
    }
    lib.notice = ""
}

/// Chooses a photo for the album draft, or takes it out of the draft when it is already in it.
action album_draft_toggle(lib: Library, p: Photo) (icon: .folder, group: "Album draft") {
    if let draft = lib.album_drafts.first() {
        draft.photos = toggled(draft.photos, p.id)
    }
}

/// Closes the album draft, saving nothing.
action cancel_album_draft(lib: Library) (label: "Cancel") {
    if let draft = lib.album_drafts.first() { lib.album_drafts.remove(draft) }
    lib.notice = "Album changes discarded"
}

/// Saves the album draft. A photo the draft names that the library no longer holds, or an album
/// another member deleted while it was open, is a change made first by someone else: the draft
/// stays as it is and says so, so they review it and save again. What the save does add and take
/// away merges with a change another member made meanwhile.
action save_album(lib: Library) (icon: .check, label: "Save album") {
    let draft = match lib.album_drafts.first() {
        .some(d) => d,
        .none => {
            return
        }
    }
    let known = lib.photos.map(p -> p.id)
    let chosen = draft.photos.filter(id -> known.contains(id))
    if chosen.len() != draft.photos.len() {
        draft.photos = chosen
        lib.notice = "Someone else changed this album. Review it and save again."
        return
    }
    let name = draft.name.trim()
    if name == "" {
        lib.notice = "Name the album first."
        return
    }
    if draft.album == "" {
        let made = lib.albums.insert(Album(name: name))
        for id in chosen {
            made.photos.add(id)
        }
        lib.album_drafts.remove(draft)
        lib.notice = "Album saved"
        return
    }
    if let album = lib.albums.find(a -> a.id == draft.album) {
        album.name = name
        // Only the photos that differ are added and taken away, so two people's choices merge.
        for p in lib.photos {
            let listed = album.photos.contains(p.id)
            let wanted = chosen.contains(p.id)
            if wanted and not listed {
                album.photos.add(p.id)
            } else if listed and not wanted { album.photos.remove(p.id) }
        }
        lib.album_drafts.remove(draft)
        lib.notice = "Album saved"
    } else {
        lib.notice = "Someone else changed this album. Review it and save again."
    }
}

/// Deletes the album the draft is of. Its photos stay in the library.
destructive action delete_album_draft(lib: Library) (icon: .trash, label: "Delete album") {
    if let draft = lib.album_drafts.first() {
        if let album = lib.albums.find(a -> a.id == draft.album) {
            lib.albums.remove(album)
            lib.notice = "Album deleted"
        } else {
            lib.notice = "Someone else changed this album. Review it and save again."
        }
        lib.album_drafts.remove(draft)
    }
}

/// Takes down what the library last had to say.
action dismiss_notice(lib: Library) (icon: .x, label: "Dismiss") {
    lib.notice = ""
}

/// The link that reaches a photo's picture: the address of its bytes, which every device of the
/// workspace reads from the content store.
action share(p: Photo) -> Text (icon: .screen_share, label: "Share") {
    photo_link(p)
}

/// Names a person on a photo, and puts the photo on that person when the library knows them.
action add_person(lib: Library, p: Photo, person: Text) (
    icon: .user,
    label: "Add person",
    group: "People",
) {
    p.people.add(person)
    if let known = lib.people.find(x -> x.name == person) { known.photos.add(p.id) }
}

/// Takes a person off a photo, and the photo off that person.
action remove_person(lib: Library, p: Photo, person: Text) (
    label: "Remove person",
    group: "People",
) {
    p.people.remove(person)
    if let known = lib.people.find(x -> x.name == person) { known.photos.remove(p.id) }
}

/// Names a person: the photos they are on say the new name too.
action rename_person(lib: Library, person: Person, to: Text) (
    icon: .pencil,
    label: "Rename person",
) {
    require to.trim() != "" "A person needs a name"
    let from = person.name
    let kept = to.trim()
    if kept == from {
        return
    }
    person.name = kept
    for p in lib.photos {
        if p.people.contains(from) {
            p.people.remove(from)
            p.people.add(kept)
        }
    }
}

/// This person's face scan, started where they have none.
action face_scan(lib: Library) -> FaceScan {
    if let held = lib.face_scans.first() { held } else { lib.face_scans.insert(FaceScan()) }
}

/// Lets this device look for faces in the photos, or stops it: turning it off ends a scan under
/// way, and keeps every name already given.
action set_recognition(lib: Library, on: Bool) (icon: .scan_line, label: "On-device recognition") {
    let scan = face_scan(lib)
    scan.on = on
    if not on {
        scan.state = ""
    }
}

/// Starts scanning the photos on this device for faces, or goes on with a paused scan: the model
/// reads twelve at a time, and the window takes the next twelve as each batch ends, until every
/// photo nobody is named on was read. Each face it finds is a suggestion of the scanner's own.
action scan_faces(lib: Library) uses image (icon: .scan_line, label: "Scan for faces") {
    require recognition_on(lib) "Turn recognition on to scan this device's photos for faces"
    let scan = face_scan(lib)
    scan.state = if read_batch(lib, scan) { "running" } else { "" }
}

/// Whether this person let the device look for faces.
fn recognition_on(lib: Library) -> Bool {
    if let s = lib.face_scans.first() { s.on } else { false }
}

/// One batch of a running scan: the next twelve photos it has not read.
action scan_step(lib: Library) uses image {
    let scan = face_scan(lib)
    if scan.state != "running" or not scan.on {
        return
    }
    if not read_batch(lib, scan) {
        scan.state = ""
    }
}

/// Reads the next twelve photos `scan` has not read and nobody is named on yet. Answers whether there were any to read.
action read_batch(lib: Library, scan: FaceScan) -> Bool uses image {
    let batch = lib.photos
        .filter(
            p -> p.picture != "" and p.people.is_empty() and not scan.scanned.contains(p.id),
        )
        .take(12)
    if batch.is_empty() {
        return false
    }
    let images = batch.map(p -> shown_picture(p))
    match try vision.faces(vision.image_model, images: images) {
        .ok(groups) => {
            for group in groups {
                let ids = batch.filter(p -> group.contains(shown_picture(p))).map(p -> p.id)
                if not ids.is_empty() and not known_face(lib, ids) {
                    let made = lib.suggestions.insert(Suggestion())
                    for id in ids {
                        made.photos.add(id)
                    }
                }
            }
        }
        .err(_) => {}
    }
    for p in batch {
        scan.scanned.add(p.id)
    }
    true
}

/// Pauses the scan under way: scanning again goes on with the next photos.
action pause_scan(lib: Library) (icon: .pause, label: "Pause scanning") {
    let scan = face_scan(lib)
    if scan.state == "running" {
        scan.state = "paused"
    }
}

/// Stops the scan under way, keeping how far it got: scanning again goes on with the photos it has
/// not read. What it found so far is kept.
action stop_scan(lib: Library) (icon: .square, label: "Stop People scan") {
    let scan = face_scan(lib)
    scan.state = ""
}

/// Deletes the face data this person's scans made on this device: the faces nobody named yet and
/// what the scan had read, so a scan starts over. The people already named are kept. The person
/// is asked once before it runs; Shift held skips the question, and Undo brings back what it
/// deleted.
destructive action delete_face_data(lib: Library) (icon: .trash, label: "Delete local face data") {
    for s in lib.suggestions.filter(x -> not x.sent) {
        lib.suggestions.remove(s)
    }
    let scan = face_scan(lib)
    scan.state = ""
    for id in scan.scanned {
        scan.scanned.remove(id)
    }
}

/// Whether a group of photos is already a suggestion, or already on a person: the same face read
/// again does not become a second suggestion.
fn known_face(lib: Library, ids: List<Text>) -> Bool {
    for s in lib.suggestions {
        if s.photos.len() == ids.len() and ids.all(id -> s.photos.contains(id)) {
            return true
        }
    }
    for p in lib.people {
        if ids.all(id -> p.photos.contains(id)) {
            return true
        }
    }
    false
}

/// Names a face: its photos join the person with that name, and the suggestion is sent, so the
/// workspace keeps it.
action approve_suggestion(lib: Library, s: Suggestion, name: Text = s.name) (
    icon: .check,
    label: "Approve the name",
) {
    require name != "" "Enter a name first"
    s.name = name
    let person = person_named(lib, name)
    for id in s.photos {
        person.photos.add(id)
        if let p = lib.photos.find(x -> x.id == id) { p.people.add(name) }
    }
    s.sent = true
    s.hidden = true
}

/// Puts a face's photos on a person the library already knows, and sends the suggestion.
action merge_suggestion(lib: Library, s: Suggestion, person: Person) (icon: .users) {
    s.name = person.name
    for id in s.photos {
        person.photos.add(id)
        if let p = lib.photos.find(x -> x.id == id) { p.people.add(person.name) }
    }
    s.sent = true
    s.hidden = true
}

/// Rejects a face this device suggested: it leaves the review list and is not offered again, since
/// its photos stay read by this person's scan. Approving a name, or setting it aside, keeps it.
destructive action reject_suggestion(lib: Library, s: Suggestion) (
    icon: .x,
    label: "Reject suggestion",
) {
    lib.suggestions.remove(s)
}

/// Sets a suggestion aside without losing it: the face leaves the list and is kept, so the
/// person can bring it back when they know who it is. The photos are not scanned into a second
/// suggestion meanwhile.
action hide_suggestion(lib: Library, s: Suggestion) (icon: .eye_off, label: "Hide the suggestion") {
    s.hidden = true
}

/// Brings a face the person set aside back into the list.
action restore_suggestion(lib: Library, s: Suggestion) (icon: .eye, label: "Show the suggestion") {
    s.hidden = false
}

/// The person the library knows by `name`, started where it knows none.
action person_named(lib: Library, name: Text) -> Person {
    if let held = lib.people.find(p -> p.name == name) {
        held
    } else { lib.people.insert(Person(name: name)) }
}

/// Starts a person the library knows, with the photos it already has of them.
action new_person(lib: Library, name: Text, photos: List<Text>) -> Person (
    icon: .user,
    label: "New person",
) {
    let made = lib.people.insert(Person(name: name))
    for id in photos {
        made.photos.add(id)
        if let p = lib.photos.find(x -> x.id == id) { p.people.add(name) }
    }
    made
}

/// Chooses the photos a person is on: each named photo joins them and carries their name, and
/// every photo they were on that is not named leaves them. A photo the library no longer holds is
/// left out, so a caller working from an older list changes what it can.
action set_person_membership(lib: Library, person: Person, photos: List<Text>) (
    icon: .user,
    label: "Set person",
) {
    let known = lib.photos.map(p -> p.id)
    let wanted = photos.filter(id -> known.contains(id))
    for p in lib.photos {
        let listed = person.photos.contains(p.id)
        let chosen = wanted.contains(p.id)
        if chosen and not listed {
            person.photos.add(p.id)
            p.people.add(person.name)
        } else if listed and not chosen {
            person.photos.remove(p.id)
            p.people.remove(person.name)
        }
    }
}

/// Merges one person into another: their photos come together under the name kept, and the name
/// merged away leaves every photo it was on.
action merge_people(lib: Library, from: Person, into: Person) (
    icon: .users,
    label: "Merge people",
) {
    for id in from.photos {
        into.photos.add(id)
    }
    for p in lib.photos {
        if p.people.contains(from.name) {
            p.people.remove(from.name)
            p.people.add(into.name)
        }
    }
    lib.people.remove(from)
}

/// Takes one photo off a person, and the person off that photo.
action split_photo(lib: Library, person: Person, photo: Text) (label: "Take off this person") {
    person.photos.remove(photo)
    if let p = lib.photos.find(x -> x.id == photo) { p.people.remove(person.name) }
}

/// Forgets a person: their name leaves every photo they were on.
destructive action remove_person_resource(lib: Library, person: Person) (
    icon: .trash,
    label: "Forget person",
) {
    for p in lib.photos {
        if p.people.contains(person.name) { p.people.remove(person.name) }
    }
    lib.people.remove(person)
}

/// Sets the place a photo was taken from where the person points on the map: the picker reports
/// the point as its latitude then its longitude.
action set_place(p: Photo, at: List<Float>) (icon: .map_pin, label: "Set place") {
    p.latitude = at.at(0) ?? 0.0
    p.longitude = at.at(1) ?? 0.0
}

/// Takes the place off a photo.
action clear_place(p: Photo) (label: "Clear place", group: "Place") {
    p.latitude = 0.0
    p.longitude = 0.0
    p.location = ""
}

/// The original picture as a file, to save where the person says.
action export_photo(p: Photo) -> File (icon: .download, label: "Save photograph") {
    if shown_picture(p) == "" {
        File.of_text("{p.name}.txt", "The picture of {p.name} is not here.")
    } else { File.at(p.name, shown_picture(p)) }
}

/// A small preview of each named photo, in the order named: the same bytes whichever device makes
/// them, so the system may run this where the pixels already are.
action make_thumbnails(lib: Library, ids: List<Text>) -> List<File> uses image (
    icon: .image,
    label: "Make thumbnails",
) {
    selected(lib, ids).filter(p -> p.picture != "").map(p -> preview_of(p))
}

/// A small preview of a photo's picture, or the picture itself where a preview cannot be made.
fn preview_of(p: Photo) -> File {
    let file = File.at(p.name, shown_picture(p))
    match file.thumbnail(512) {
        .some(small) => small,
        .none => file,
    }
}

/// Copies the link that reaches the photo's picture onto the person's clipboard, so they can send
/// it to someone; a device without a clipboard, or one that refuses, is said so.
action copy_link(lib: Library, p: Photo) uses clipboard (icon: .link, label: "Copy link") {
    let link = photo_link(p)
    if link == "" {
        lib.notice = "This photo has no link yet."
    } else {
        let copied = clipboard.copy(link)
        lib.notice = if copied {
            "The link to the picture is on the clipboard."
        } else {
            "The link could not be copied to the clipboard."
        }
    }
}

/// The address a photo's picture reads at, or an empty text where the bytes are not here.
fn photo_link(p: Photo) -> Text {
    shown_picture(p)
}

/// The photo after `p` in the library's order, if there is one.
fn next_id(lib: Library, p: Photo) -> Text {
    let at = lib.photos.index_of(p) ?? 0
    if let after = lib.photos.at(at + 1) { after.id } else { p.id }
}

/// The photo before `p` in the library's order, if there is one.
fn previous_id(lib: Library, p: Photo) -> Text {
    let at = lib.photos.index_of(p) ?? 0
    if at > 0 {
        if let before = lib.photos.at(at - 1) { before.id } else { p.id }
    } else { p.id }
}

/// Whether `place` shows the photo `p`: the whole library, the favorites, or an album it is in.
fn shown(lib: Library, place: Text, p: Photo) -> Bool {
    if place == "library" or place == "timeline" {
        true
    } else if place == "favorites" {
        p.favorite
    } else if place == "people" {
        not p.people.is_empty()
    } else if place == "tags" {
        not p.tags.is_empty()
    } else if place == "folders" {
        p.folder != ""
    } else if place == "places" {
        p.location != "" or p.latitude != 0.0 or p.longitude != 0.0
    } else if let person = lib.people.find(x -> x.id == place) {
        person.photos.contains(p.id)
    } else if let album = lib.albums.find(a -> a.id == place) {
        album.photos.contains(p.id)
    } else { false }
}

/// What a place is called, over the library's content.
fn place_title(lib: Library, place: Text) -> Text {
    if place == "library" {
        "Library"
    } else if place == "timeline" {
        "Timeline"
    } else if place == "favorites" {
        "Favorites"
    } else if place == "albums" {
        "Albums"
    } else if place == "people" {
        "People"
    } else if place == "tags" {
        "Tags"
    } else if place == "folders" {
        "Folders"
    } else if place == "places" {
        "Places"
    } else if place == "analysis" {
        "Analysis"
    } else if let person = lib.people.find(x -> x.id == place) {
        person.name
    } else if let album = lib.albums.find(a -> a.id == place) { album.name } else { "Photos" }
}

/// The workspace's photo library: its photos as a grid, the albums people made beside them, and
/// the one photo a person opened large in the window.
view library(lib: Library) {
    state place: Text = "library"
    state viewing: Text = ""
    state selecting: Bool = false
    state big: Bool = false
    state selection: List<Text> = []
    state presenting: Bool = false
    state slide: Int = 0
    state zoom: Float = 1.0
    state confirming: Bool = false
    state shared: Text = ""
    state cropping: Bool = false
    state crop_edges: List<Float> = [0.0, 0.0, 1.0, 1.0]
    // The details of many photos at once: open while the person edits the selection, and what
    // they typed in each field, empty for a field they left alone.
    state editing_details: Bool = false
    state details_tags_add: Text = ""
    state details_tags_remove: Text = ""
    state details_people_add: Text = ""
    state details_people_remove: Text = ""
    state details_folder: Text = ""
    state details_captured: Text = ""
    state details_description: Text = ""
    state details_place: Text = ""
    state details_setting_place: Bool = false
    state details_latitude: Float = 0.0
    state details_longitude: Float = 0.0
    // The month and the day the timeline is opened at, empty for every month and every day.
    state timeline_month: Text = ""
    state timeline_day: Text = ""
    // Whether the person is about to delete the album their draft is of.
    state album_delete_confirm: Bool = false
    // Whether the viewer shows the photograph as it came rather than as the person edited it.
    state comparing: Bool = false
    // Whether the import report lists each file it could not read: Details opens them, and the
    // report stays either way.
    state import_details: Bool = false
    // Which part of the batch details is shown: the folder, tags and people, or the time and
    // place. The labels are the values.
    state details_section: Text = "Organize"
    // Whether the person the place shows is choosing whom to merge into.
    state merging_person: Bool = false
    // The places the launcher, the palette, an agent or a script opens Photos at.
    on show library "Library" (icon: .image): set(place, "library").then(set(viewing, ""))
    on show timeline "Timeline" (icon: .clock): set(place, "timeline").then(set(viewing, ""))
    on show favorites "Favorites" (icon: .star): set(place, "favorites").then(set(viewing, ""))
    on show albums "Albums" (icon: .folder): set(place, "albums").then(set(viewing, ""))
    on show people "People" (icon: .users): set(place, "people").then(set(viewing, ""))
    on show places "Places" (icon: .map_pin): set(place, "places").then(set(viewing, ""))
    on show analysis "Photo analysis" (icon: .sparkles): set(place, "analysis")
        .then(set(viewing, ""))
    ui.NavShell(
        content_kind: if viewing == "" and (place == "library" or place == "favorites") {
            .grid
        } else { .page },
        sidebar_collapse: .drawer,
        title: if let p = lib.photos.find(x -> x.id == viewing) {
            p.name
        } else { place_title(lib, place) },
        sidebar_title: "Photos",
    ) {
        // A picture dropped anywhere on the window joins the library.
        on drop(files: List<File>): import_folder(lib, files)
        actions: {
            ui.SearchButton()
            if selecting {
                ui.Button("Select all", icon: .check) {
                    on press: set(selection, place_ids(lib, place))
                }
                ui.Button("Clear selection", icon: .trash) {
                    on press: set(selection, [])
                }
                if not selection.is_empty() {
                    ui.Button("Edit details", icon: .pencil) {
                        on press: set(details_tags_add, "")
                            .then(set(details_tags_remove, ""))
                            .then(set(details_people_add, ""))
                            .then(set(details_people_remove, ""))
                            .then(set(details_folder, ""))
                            .then(set(details_captured, ""))
                            .then(set(details_description, ""))
                            .then(set(details_place, ""))
                            .then(set(details_setting_place, false))
                            .then(set(details_latitude, 0.0))
                            .then(set(details_longitude, 0.0))
                            .then(set(editing_details, true))
                    }
                    ui.Button("Favorite selected", icon: .star) {
                        on press: favorite_selected(lib, selection)
                    }
                    if not lib.albums.is_empty() {
                        ui.MenuButton("Add to album", icon: .folder) {
                            for a in lib.albums {
                                ui.MenuItem(a.name) {
                                    on choose: add_selected_to_album(a, selection)
                                }
                            }
                        }
                    }
                    ui.Button("Remove selected", icon: .trash, role: .destructive) {
                        on press: remove_selected(lib, selection)
                    }
                }
                ui.Button("Done", icon: .check, role: .primary) {
                    on press: set(selecting, false).then(set(selection, []))
                }
            } else {
                ui.Button("Open", icon: .image, role: .primary) {
                    on press: file.choose(
                        import_photo(lib),
                        accept: ["image/png", "image/jpeg", "image/webp"],
                        then: chosen -> chooser_answered(lib, chosen),
                    )
                }
                ui.Button("Import folder", icon: .folder, role: .plain, in_menu: space.compact) {
                    on press: file.choose_folder(
                        import_folder_at(lib),
                        accept: ["image/png", "image/jpeg", "image/webp"],
                        then: chosen -> chooser_answered(lib, chosen),
                    )
                }
                ui.Button("New album", icon: .folder_plus, role: .plain) {
                    on press: start_album_draft(lib, "")
                }
                ui.Button("Select", icon: .check, role: .plain) {
                    on press: set(selecting, true)
                }
                ui.Button(
                    if big { "Smaller thumbnails" } else { "Larger thumbnails" },
                    icon: if big { .layout_grid } else { .maximize },
                    role: .plain,
                ) {
                    on press: set(big, not big)
                }
                if not lib.photos.is_empty() {
                    ui.Button("Present", icon: .play, role: .plain) {
                        on press: set(slide, 0).then(set(presenting, true))
                    }
                }
                ui.Button("Refresh library", icon: .refresh, in_menu: true) {
                    on press: reindex(lib)
                }
                if vision.analysis.phase == "running" {
                    ui.Button(
                        "Analyzing {vision.analysis.completed} of {vision.analysis.total}",
                        icon: .pause,
                    ) {
                        on press: vision.pause(vision.analysis)
                    }
                } else if vision.analysis.phase == "paused" {
                    ui.Button("Analysis paused", icon: .play) {
                        on press: vision.resume(vision.analysis)
                    }
                } else if not lib.photos.is_empty() and vision.image_model.available {
                    ui.Button("Analyze photos", icon: .sparkles) {
                        on press: vision.start(vision.analysis)
                    }
                }
            }
        }
        sidebar: {
            ui.NavList(selected: place) {
                ui.NavItem("library", "Library", icon: .image, count: lib.photos.len()) {
                    on select: set(place, "library").then(set(viewing, ""))
                }
                ui.NavItem(
                    "favorites",
                    "Favorites",
                    icon: .star,
                    count: lib.photos.count(p -> p.favorite),
                ) {
                    on select: set(place, "favorites").then(set(viewing, ""))
                }
                ui.NavItem("albums", "Albums", icon: .folder) {
                    on select: set(place, "albums").then(set(viewing, ""))
                }
                ui.NavItem("timeline", "Timeline", icon: .clock) {
                    on select: set(place, "timeline").then(set(viewing, ""))
                }
                ui.NavSection("Organize") {
                    ui.NavItem("people", "People", icon: .users) {
                        on select: set(place, "people").then(set(viewing, ""))
                    }
                    ui.NavItem("tags", "Tags", icon: .tag) {
                        on select: set(place, "tags").then(set(viewing, ""))
                    }
                    ui.NavItem("folders", "Folders", icon: .folder) {
                        on select: set(place, "folders").then(set(viewing, ""))
                    }
                    ui.NavItem("places", "Places", icon: .map_pin) {
                        on select: set(place, "places").then(set(viewing, ""))
                    }
                    ui.NavItem("analysis", "Analysis", icon: .sparkles) {
                        on select: set(place, "analysis").then(set(viewing, ""))
                    }
                }
                if not lib.albums.is_empty() {
                    ui.NavSection("Albums") {
                        for a in lib.albums {
                            ui.NavItem(a.id, a.name, icon: .folder) {
                                on select: set(place, a.id).then(set(viewing, ""))
                            }
                        }
                    }
                }
                if not lib.people.is_empty() {
                    ui.NavSection("People") {
                        for person in lib.people {
                            ui.NavItem(person.id, person.name, icon: .user) {
                                on select: set(place, person.id).then(set(viewing, ""))
                            }
                        }
                    }
                }
            }
        }
        content: {
            stack(padding: if space.compact { .sibling } else { .group }, gap: .related, fill) {
                // What the last import did: what arrived, and what could not, so a folder of a
                // thousand pictures says at once how many of them the library has.
                if lib.import_job != "" {
                    import_progress(lib)
                } else if lib.import_found > 0 or not lib.import_issues.is_empty() {
                    ui.Banner(
                        if lib.import_found == 0 {
                            "Nothing could be imported"
                        } else if lib.import_stopped {
                            "Import stopped: {lib.import_done} of {lib.import_found} imported"
                        } else {
                            "Imported {lib.import_done} of {lib.import_found}"
                        },
                        message: if lib.import_issues.is_empty() {
                            "Every file became a photo."
                        } else { lib.import_issues.join(", ") },
                        kind: if lib.import_issues.is_empty() { .info } else { .warning },
                        action: "Dismiss",
                    ) {
                        on act: dismiss_import(lib)
                    }
                    if not lib.unread.is_empty() {
                        ui.Button("Try again", icon: .refresh) {
                            on press: retry_import(lib)
                        }
                    }
                    if not lib.import_issues.is_empty() {
                        ui.Button(
                            if import_details { "Hide details" } else { "Details" },
                            icon: .list,
                        ) {
                            on press: set(import_details, not import_details)
                        }
                    }
                }
                // Each file that did not become a photo: its name and why, so a folder's
                // problems are read one at a time rather than counted, once the person asks for
                // the details.
                if import_details and lib.import_job == "" and not lib.import_issues.is_empty() {
                    ui.Section("What could not be read") {
                        for issue in lib.import_issues {
                            ui.ListRow(title: issue, icon: .circle_alert)
                        }
                    }
                }
                if lib.notice != "" {
                    ui.Banner(lib.notice, kind: .info, action: "Dismiss") {
                        on act: dismiss_notice(lib)
                    }
                }
                if presenting {
                    present(lib, slide, presenting)
                } else if editing_details {
                    batch_details(
                        lib,
                        editing_details,
                        selecting,
                        selection,
                        details_section,
                        details_tags_add,
                        details_tags_remove,
                        details_people_add,
                        details_people_remove,
                        details_folder,
                        details_captured,
                        details_description,
                        details_place,
                        details_setting_place,
                        details_latitude,
                        details_longitude,
                    )
                } else if drafting(lib, place) {
                    album_editor(lib, album_delete_confirm)
                } else if let p = lib.photos.find(x -> x.id == viewing) {
                    ui.PageSlide(level: 1) {
                        viewer(
                            lib,
                            p,
                            viewing,
                            zoom,
                            confirming,
                            shared,
                            cropping,
                            crop_edges,
                            comparing,
                        )
                    }
                } else if let album = lib.albums.find(a -> a.id == place) {
                    album_place(
                        lib,
                        album,
                        place,
                        viewing,
                        selecting,
                        selection,
                        confirming,
                        shared,
                        comparing,
                        big,
                    )
                } else if place == "people" {
                    people_list(lib, place, viewing)
                } else if place == "analysis" {
                    analysis_page(lib)
                } else if place == "albums" {
                    albums_page(lib, place, viewing)
                } else if let person = lib.people.find(x -> x.id == place) {
                    person_place(
                        lib,
                        person,
                        place,
                        viewing,
                        selecting,
                        selection,
                        confirming,
                        shared,
                        comparing,
                        big,
                        merging_person,
                    )
                } else if lib.photos.filter(p -> shown(lib, place, p)).is_empty() {
                    empty_place(lib, place)
                } else if place == "timeline" {
                    timeline_page(lib, viewing, timeline_month, timeline_day)
                } else if place == "places" {
                    places_page(lib, viewing)
                } else {
                    library_grid(
                        lib,
                        place,
                        viewing,
                        selecting,
                        selection,
                        confirming,
                        shared,
                        comparing,
                        big,
                    )
                }
            }
        }
    }
}

/// The import under way, as its job's record says it now: how many pictures it has read of how
/// many, what it could not, and a way to stop it.
view import_progress(lib: Library) {
    row(gap: .related, align: .center) {
        // The record is the import's own words: one this window cannot read is a fault, and
        // the person is told they can stop it rather than shown a story of progress.
        if let j = engine.job(lib.import_job) {
            match json.decode<ImportRecord>(j.detail) {
                .ok(now) => {
                    ui.ProgressBar(
                        value: if now.found > 0 {
                            now.done.to_float() / now.found.to_float()
                        } else { 0.0 },
                        label: "Importing {now.done} of {now.found}",
                        fill,
                    )
                    if not now.issues.is_empty() {
                        ui.Text(
                            "{now.issues.len()} could not be read",
                            role: .caption,
                            secondary: true,
                        )
                    }
                }
                .err(_) => {
                    ui.Text("This import could not be read. Stop it and try again.", role: .caption)
                }
            }
        }
        ui.Button("Stop", icon: .square) {
            on press: stop_import(lib)
        }
    }
}

/// The slide after `slide`, back at the first after the last: a presentation goes round.
fn next_slide(slide: Int, count: Int) -> Int {
    if count <= 0 { 0 } else if slide + 1 >= count { 0 } else { slide + 1 }
}

/// A presentation: the library one picture at a time, each on screen for its time, the slide the
/// window keeps advanced on the frame's clock. Previous, Next and Stop work beside it.
view present(lib: Library, slide: State<Int>, presenting: State<Bool>) {
    if let p = lib.photos.at(slide) {
        stack(fill) {
            ui.Slideshow(image: shown_picture(p), alt: p.name, seconds: 5.0, fill) {
                on next: set(slide, next_slide(slide, lib.photos.len()))
            }
            row(gap: .related, align: .center, wrap: true) {
                ui.Button("Previous", icon: .chevron_left) {
                    on press: set(slide, (slide - 1).max(0))
                }
                ui.Button("Next", icon: .chevron_right) {
                    on press: set(slide, next_slide(slide, lib.photos.len()))
                }
                ui.Button("Stop", icon: .square) {
                    on press: set(presenting, false)
                }
            }
        }
    } else {
        ui.Button("Stop", icon: .square) {
            on press: set(presenting, false)
        }
    }
}

/// The people the library knows, each a row opening the photos they are on.
view people_list(lib: Library, place: State<Text>, viewing: State<Text>) {
    // Whether the faces the person set aside are shown beside the ones still to name.
    state show_hidden: Bool = false
    let waiting = lib.suggestions.filter(s -> not s.hidden and not s.sent)
    let set_aside = lib.suggestions.filter(s -> s.hidden and not s.sent)
    ui.Scroll(fill_height: true) {
        stack(gap: .section) {
            face_recognition(lib)
            // The faces nobody has named: each is this device's own until its name is approved, so
            // another member's suggestions never appear here.
            if not waiting.is_empty() {
                ui.Section("Faces to name") {
                    for s in waiting {
                        stack(gap: .tight) {
                            row(gap: .tight, align: .center) {
                                ui.Avatar(name: s.name)
                                ui.TextInput(bind: s.name, placeholder: "Name this person", fill)
                                ui.Button("Approve", icon: .check, role: .primary) {
                                    on press: approve_suggestion(lib, s, s.name)
                                }
                                if not lib.people.is_empty() {
                                    ui.MenuButton("Merge", icon: .users) {
                                        for person in lib.people {
                                            ui.MenuItem(person.name) {
                                                on choose: merge_suggestion(lib, s, person)
                                            }
                                        }
                                    }
                                }
                                ui.Button(
                                    "Hide",
                                    icon: .eye_off,
                                    icon_only: true,
                                    accessible_name: "Hide the suggestion",
                                ) {
                                    on press: hide_suggestion(lib, s)
                                }
                                ui.Button(
                                    "Reject",
                                    icon: .x,
                                    icon_only: true,
                                    role: .destructive,
                                    accessible_name: "Reject suggestion",
                                ) {
                                    on press: reject_suggestion(lib, s)
                                }
                            }
                            ui.Text(
                                "{s.photos.len()} photos suggested on this device, shared only once you name it.",
                                role: .caption,
                                secondary: true,
                            )
                        }
                    }
                }
            }
            // The faces set aside: kept, and out of the way, until the person asks for them again.
            if not set_aside.is_empty() {
                ui.Section("Hidden faces") {
                    ui.Button(
                        if show_hidden { "Hide them again" } else { "Show hidden faces" },
                        icon: if show_hidden { .eye_off } else { .eye },
                    ) {
                        on press: set(show_hidden, not show_hidden)
                    }
                    if show_hidden {
                        for s in set_aside {
                            row(gap: .tight, align: .center) {
                                ui.Avatar(name: s.name)
                                ui.TextInput(bind: s.name, placeholder: "Name this person", fill)
                                ui.Button("Approve", icon: .check, role: .primary) {
                                    on press: approve_suggestion(lib, s, s.name)
                                }
                                ui.Button("Show again", icon: .eye) {
                                    on press: restore_suggestion(lib, s)
                                }
                                ui.Button(
                                    "Reject",
                                    icon: .x,
                                    icon_only: true,
                                    role: .destructive,
                                    accessible_name: "Reject suggestion",
                                ) {
                                    on press: reject_suggestion(lib, s)
                                }
                            }
                        }
                    }
                }
            }
            if lib.people.is_empty() and waiting.is_empty() and set_aside.is_empty() {
                ui.EmptyState(
                    "No people yet",
                    message: "The vision service proposes the people in your photos; name them, merge them and split them here.",
                    icon: .users,
                    inline: true,
                )
            } else if not lib.people.is_empty() {
                for person in lib.people {
                    ui.ListRow(title: person.name, secondary: "{person.photos.len()} photos") {
                        on activate: set(place, person.id).then(set(viewing, ""))
                    }
                }
            }
        }
    }
}

/// This person's on-device recognition: the switch, how far a scan has got, pause and go on,
/// and deleting the face data it made. A running scan takes its next batch as each one ends.
view face_recognition(lib: Library) {
    let scan = lib.face_scans.first()
    let on = if let s = scan { s.on } else { false }
    let state = if let s = scan { s.state } else { "" }
    let scanned = if let s = scan { s.scanned.len() } else { 0 }
    let total = lib.photos.filter(p -> p.picture != "" and p.people.is_empty()).len()
    ui.Section("On-device recognition") {
        ui.Toggle(shown: on, label: "Recognize faces in the photos on this device") {
            on check(now): set_recognition(lib, now)
        }
        if not on {
            ui.Text(
                "Recognition is off. Turn it on to get suggestions from this device.",
                role: .caption,
                secondary: true,
            )
        } else if not vision.image_model.available {
            ui.Text(vision.image_model.detail, role: .caption, secondary: true)
        } else if state == "running" {
            every 1s: scan_step(lib)
            row(gap: .related, align: .center) {
                ui.ProgressBar(
                    value: if total > 0 { scanned.to_float() / total.to_float() } else { 0.0 },
                    label: "Scanned {scanned} of {total} photos",
                    fill,
                )
                ui.Button("Pause scanning", icon: .pause) {
                    on press: pause_scan(lib)
                }
                ui.Button("Stop People scan", icon: .square) {
                    on press: stop_scan(lib)
                }
            }
        } else {
            row(gap: .related, align: .center) {
                if state == "paused" {
                    ui.Text("Scanning is paused at {scanned} of {total} photos.", fill)
                }
                ui.Button(
                    if state == "paused" { "Go on scanning" } else { "Scan for faces" },
                    icon: .scan_line,
                ) {
                    on press: scan_faces(lib)
                }
            }
        }
        if scanned > 0 or not lib.suggestions.filter(x -> not x.sent).is_empty() {
            // The system asks the person once before it acts, and says what it deletes.
            ui.Button("Delete local face data", icon: .trash, role: .destructive) {
                on press: delete_face_data(lib)
            }
        }
    }
}

/// One person in a list: their name and how many photos they are on.
view person_row(p: Person) {
    ui.ListRow(title: p.name, secondary: "{p.photos.len()} photos")
}

/// A person's own page: their name, and the photos the library keeps of them.
view person(p: Person) {
    ui.NavShell(content_kind: .page, title: p.name) {
        content: {
            stack(padding: .group, gap: .related, max: 44rem) {
                ui.Text(p.name, role: .title)
                ui.Text("{p.photos.len()} photos", role: .caption, secondary: true)
                ui.Text(
                    "Name them, merge them and browse their photos in People.",
                    role: .caption,
                    secondary: true,
                )
            }
        }
    }
}

/// What the selected photos' places say: the one place they all hold, the word for differing
/// places where they were taken in different ones, and the word for an empty place where none
/// of them has one.
fn place_value(photos: List<Photo>) -> Text {
    let values = photos.map(
        p -> if p.location == "" and p.latitude == 0.0 and p.longitude == 0.0 {
            ""
        } else if p.location == "" {
            "{p.latitude}, {p.longitude}"
        } else {
            "{p.location} ({p.latitude}, {p.longitude})"
        },
    )
    shared_names_line(values)
}

/// The details of many photos at once: what the selected photos agree on, the word Mixed where
/// they differ, and the one change the person makes to all of them. Only a field they fill in is
/// changed; every other field keeps what each photo has. The fields are shown in two parts —
/// Organize, the folder, tags and people, and Time and place, when and where they were taken — as
/// the person switches between them, and each part offers to clear what it holds.
view batch_details(
    lib: Library,
    editing: State<Bool>,
    selecting: State<Bool>,
    selection: State<List<Text>>,
    section: State<Text>,
    tags_add: State<Text>,
    tags_remove: State<Text>,
    people_add: State<Text>,
    people_remove: State<Text>,
    folder: State<Text>,
    captured: State<Text>,
    description: State<Text>,
    place: State<Text>,
    setting_place: State<Bool>,
    latitude: State<Float>,
    longitude: State<Float>,
) {
    let chosen = selected(lib, selection)
    stack(padding: .group, gap: .related, max: 44rem) {
        ui.Text("Details of {chosen.len()} photos", role: .title)
        ui.Text(
            "Only the fields you fill in change; every photo keeps the rest. A field the photos differ in says Mixed.",
            role: .caption,
            secondary: true,
        )
        row(gap: .tight) {
            ui.Button("Organize", icon: .folder, toggled: section == "Organize") {
                on press: set(section, "Organize")
            }
            ui.Button("Time and place", icon: .clock, toggled: section == "Time and place") {
                on press: set(section, "Time and place")
            }
        }
        if section == "Organize" {
            ui.Section("Organize") {
                stack(gap: .related) {
                    ui.Text(
                        "Folder: {shared_line(chosen.map(p -> p.folder))}",
                        role: .caption,
                        secondary: true,
                    )
                    ui.TextInput(bind: folder, placeholder: "Folder to give every photo", fill)
                    ui.Text(
                        "Description: {shared_line(chosen.map(p -> p.description))}",
                        role: .caption,
                        secondary: true,
                    )
                    ui.TextInput(
                        bind: description,
                        placeholder: "Description to give every photo",
                        lines: 2,
                        fill,
                    )
                }
            }
            ui.Section("Tags") {
                stack(gap: .related) {
                    ui.Text(
                        "Tags: {shared_names_line(chosen.map(p -> names_of(p.tags.map(t -> t))))}",
                        role: .caption,
                        secondary: true,
                    )
                    row(gap: .related, wrap: true) {
                        ui.TextInput(
                            bind: tags_add,
                            placeholder: "Tags to add, separated by commas",
                            fill,
                        )
                        ui.TextInput(
                            bind: tags_remove,
                            placeholder: "Tags to take off, separated by commas",
                            fill,
                        )
                    }
                    if chosen.any(p -> not p.tags.is_empty()) {
                        ui.Button("Clear tags", icon: .trash) {
                            on press: edit_selected(lib, selection, tags: .clear)
                        }
                    }
                }
            }
            ui.Section("People") {
                stack(gap: .related) {
                    ui.Text(
                        "People: {shared_names_line(chosen.map(p -> names_of(p.people.map(n -> n))))}",
                        role: .caption,
                        secondary: true,
                    )
                    row(gap: .related, wrap: true) {
                        ui.TextInput(
                            bind: people_add,
                            placeholder: "People to add, separated by commas",
                            fill,
                        )
                        ui.TextInput(
                            bind: people_remove,
                            placeholder: "People to take off, separated by commas",
                            fill,
                        )
                    }
                    if chosen.any(p -> not p.people.is_empty()) {
                        ui.Button("Clear people", icon: .trash) {
                            on press: edit_selected(lib, selection, people: .clear)
                        }
                    }
                }
            }
            if chosen.any(p -> p.folder != "") {
                ui.Button("Clear folder", icon: .trash) {
                    on press: edit_selected(lib, selection, folder: .clear)
                }
            }
        } else {
            ui.Section("Time and place") {
                stack(gap: .related) {
                    ui.Text(
                        "Captured: {shared_line(chosen.map(p -> p.captured_at))}",
                        role: .caption,
                        secondary: true,
                    )
                    ui.TextInput(
                        bind: captured,
                        placeholder: "Captured time to give every photo",
                        fill,
                    )
                    if chosen.any(p -> p.captured_at != "") {
                        ui.Button("Clear capture time", icon: .trash) {
                            on press: edit_selected(lib, selection, captured_at: .clear)
                        }
                    }
                    ui.Text("Place: {place_value(chosen)}", role: .caption, secondary: true)
                    ui.Checkbox(bind: setting_place, label: "Give every photo the same place")
                    if setting_place {
                        ui.TextInput(bind: place, placeholder: "Place name", fill)
                        row(gap: .related, wrap: true) {
                            ui.NumberInput(
                                bind: latitude,
                                min: -90.0,
                                max: 90.0,
                                precision: 6,
                                label: "Latitude",
                            )
                            ui.NumberInput(
                                bind: longitude,
                                min: -180.0,
                                max: 180.0,
                                precision: 6,
                                label: "Longitude",
                            )
                        }
                    }
                    if chosen.any(p -> p.location != "" or p.latitude != 0.0 or p.longitude != 0.0) {
                        ui.Button("Clear location", icon: .trash) {
                            on press: edit_selected(lib, selection, place: .clear)
                        }
                    }
                }
            }
        }
        row(gap: .related, align: .center, wrap: true) {
            ui.Button("Save", icon: .check, role: .primary) {
                on press: edit_selected(
                        lib,
                        selection,
                        tags: if names_from(tags_add).is_empty() { .keep } else { .add },
                        tag_names: names_from(tags_add),
                        tags_off: names_from(tags_remove),
                        people: if names_from(people_add).is_empty() { .keep } else { .add },
                        person_names: names_from(people_add),
                        people_off: names_from(people_remove),
                        folder: if folder.trim() == "" { .keep } else { .set },
                        folder_text: if folder.trim() == "" { .none } else { .some(folder.trim()) },
                        captured_at: if captured.trim() == "" { .keep } else { .set },
                        captured_text: if captured.trim() == "" {
                            .none
                        } else { .some(captured.trim()) },
                        description: if description.trim() == "" { .keep } else { .set },
                        description_text: if description.trim() == "" {
                            .none
                        } else { .some(description.trim()) },
                        place: if setting_place { .set } else { .keep },
                        place_name: if place.trim() == "" { .none } else { .some(place.trim()) },
                        latitude: latitude,
                        longitude: longitude,
                    )
                    .then(set(editing, false))
                    .then(set(selecting, false))
                    .then(set(selection, []))
            }
            ui.Button("Cancel") {
                on press: set(editing, false)
            }
        }
    }
}

/// The library as a grid of pictures: each a card the person opens large. The grid builds only the
/// cards it shows, so a library of ten thousand scrolls as one.
view library_grid(
    lib: Library,
    place: Text,
    viewing: State<Text>,
    selecting: State<Bool>,
    selection: State<List<Text>>,
    confirming: State<Bool>,
    shared: State<Text>,
    comparing: State<Bool>,
    big: Bool,
) {
    let photos = lib.photos.filter(p -> shown(lib, place, p))
    if selecting {
        ui.MediaGrid(size: if big { .regular } else { .small }, fill) {
            // A press with shift, or a drag over the cards, takes the range of cards it covers
            // as the selection: what a person expects of a grid of photographs.
            on select(picked: List<Photo>): set(selection, picked.map(x -> x.id))
            for p in photos {
                ui.MediaCard(
                    p,
                    title: p.name,
                    picture: card_picture(p),
                    mark: if p.favorite { .star },
                    mark_label: if p.favorite and p.captured_at != "" { "Favorite" },
                    meta: card_state(p),
                    selected: selection.contains(p.id),
                ) {
                    on activate: set(selection, toggled(selection, p.id))
                }
            }
        }
    } else {
        ui.MediaGrid(size: if big { .regular } else { .small }, fill) {
            for p in photos {
                ui.MediaCard(
                    p,
                    title: p.name,
                    picture: card_picture(p),
                    mark: if p.favorite { .star },
                    mark_label: if p.favorite and p.captured_at != "" { "Favorite" },
                    meta: card_state(p),
                ) {
                    on activate: check_picture(p)
                        .then(set(viewing, p.id))
                        .then(set(confirming, false))
                        .then(set(shared, ""))
                        .then(set(comparing, false))
                }
            }
        }
    }
}

/// The month a capture time names, as `2026-07`: what the timeline opens a month at.
fn capture_month(when: Text) -> Text {
    day_word(capture_day(when)).slice(0, 7)
}

/// The library by the day each photograph was taken: newest first, a heading for each day and
/// its photographs under it, and those the camera gave no time for at the end. The month and the
/// day a person picks narrow it to that month or that day, and picking none shows them all.
view timeline_page(lib: Library, viewing: State<Text>, month: State<Text>, day: State<Text>) {
    // Whether the timeline shows more photographs in a row, smaller: the person's own way of
    // seeing a day at a glance or one picture at a time.
    state dense: Bool = false
    let dated = lib.photos.filter(p -> p.captured_at != "").sort_by(p -> p.captured_at, desc)
    let undated = lib.photos.filter(p -> p.captured_at == "")
    let months = dated
        .group(p -> capture_month(p.captured_at))
        .sort_by(g -> g.key, desc)
        .map(g -> g.key)
    let days = dated
        .filter(p -> month == "" or capture_month(p.captured_at) == month)
        .group(p -> day_word(capture_day(p.captured_at)))
        .sort_by(g -> g.key, desc)
        .map(g -> g.key)
    let opened = dated.filter(
        p -> (month == "" or capture_month(p.captured_at) == month)
            and (day == "" or day_word(capture_day(p.captured_at)) == day),
    )
    ui.Scroll(fill_height: true) {
        stack(gap: .section, fill) {
            row(gap: .tight, align: .center, wrap: true) {
                ui.MenuButton(if month == "" { "All months" } else { month }, icon: .calendar) {
                    ui.MenuItem("All months") {
                        on choose: set(month, "").then(set(day, ""))
                    }
                    for m in months {
                        ui.MenuItem(m) {
                            on choose: set(month, m).then(set(day, ""))
                        }
                    }
                }
                ui.Button(
                    if dense { "Show fewer photos" } else { "Show more photos" },
                    icon: if dense { .layout_grid } else { .maximize },
                ) {
                    on press: set(dense, not dense)
                }
                if month != "" {
                    ui.MenuButton(if day == "" { "Every day" } else { day }, icon: .calendar) {
                        ui.MenuItem("Every day") {
                            on choose: set(day, "")
                        }
                        for d in days {
                            ui.MenuItem(d) {
                                on choose: set(day, d)
                            }
                        }
                    }
                }
            }
            for d in opened.group(p -> capture_day(p.captured_at)).sort_by(g -> g.key, desc) {
                stack(gap: .related) {
                    ui.Text(day_word(d.key), role: .subheading)
                    ui.MediaGrid(size: if dense { .small } else { .regular }, fill) {
                        for p in d.items {
                            ui.MediaCard(
                                p,
                                title: p.name,
                                picture: card_picture(p),
                                meta: card_state(p),
                            ) {
                                on activate: set(viewing, p.id)
                            }
                        }
                    }
                }
            }
            if not undated.is_empty() and month == "" and day == "" {
                stack(gap: .related) {
                    ui.Text("No capture date", role: .subheading)
                    ui.MediaGrid(size: if dense { .small } else { .regular }, fill) {
                        for p in undated {
                            ui.MediaCard(
                                p,
                                title: p.name,
                                picture: card_picture(p),
                                meta: card_state(p),
                            ) {
                                on activate: set(viewing, p.id)
                            }
                        }
                    }
                }
            }
        }
    }
}

/// The places the library's photographs were taken: a map with a pin for each one that says
/// where it was taken, opening the photograph, and the ones whose place is only a name under it.
view places_page(lib: Library, viewing: State<Text>) {
    state list: Bool = false
    let mapped = lib.photos.filter(p -> p.latitude != 0.0 or p.longitude != 0.0)
    let named = lib.photos.filter(
        p -> p.location != "" and p.latitude == 0.0 and p.longitude == 0.0,
    )
    stack(gap: .group, fill) {
        row(gap: .tight) {
            ui.Button("Map", icon: .map_pin, toggled: not list) {
                on press: set(list, false)
            }
            ui.Button("List", icon: .list, toggled: list) {
                on press: set(list, true)
            }
        }
        if list {
            ui.VirtualList(selection_follows_focus: true, in_column: false) {
                on activate(p: Photo): set(viewing, p.id)
                for p in [mapped, named].flat_map(x -> x) {
                    ui.ListItem(item: p) {
                        ui.ListRow(
                            title: p.name,
                            secondary: if p.location != "" {
                                p.location
                            } else { "{p.latitude}, {p.longitude}" },
                            icon: .map_pin,
                        )
                    }
                }
            }
        } else {
            // The photographs on the world: each a card that keeps the size it is given on screen
            // at every zoom, standing on the place it was taken.
            if let first = mapped.first() {
                ui.Map(
                    name: "Places",
                    latitude: first.latitude,
                    longitude: first.longitude,
                    world: true,
                    aspect: 1.6,
                ) {
                    for p in mapped {
                        ui.MapPin(
                            name: p.name,
                            latitude: p.latitude,
                            longitude: p.longitude,
                            width: 96,
                            height: 96,
                        ) {
                            ui.MediaCard(p, picture: card_picture(p), meta: card_state(p)) {
                                on activate: set(viewing, p.id)
                            }
                        }
                    }
                }
            }
            if not named.is_empty() {
                ui.Text("Named places", role: .caption, secondary: true)
                ui.MediaGrid(size: .small, fill) {
                    for p in named {
                        ui.MediaCard(
                            p,
                            title: p.name,
                            picture: card_picture(p),
                            meta: card_state(p),
                        ) {
                            on activate: set(viewing, p.id)
                        }
                    }
                }
            }
        }
    }
}

/// What a place says while it holds no photos.
view empty_place(lib: Library, place: Text) {
    if place == "favorites" {
        ui.EmptyState("No favorites yet", message: "Star a photo to find it here.", icon: .star)
    } else if place == "people" {
        ui.EmptyState(
            "No people yet",
            message: "Name the people on a photo in its details.",
            icon: .users,
        )
    } else if place == "tags" {
        ui.EmptyState("No tags yet", message: "Tag a photo in its details.", icon: .tag)
    } else if place == "folders" {
        ui.EmptyState(
            "No folders yet",
            message: "A photo's folder is where the library knows it came from.",
            icon: .folder,
        )
    } else if place == "places" {
        ui.EmptyState(
            "No places yet",
            message: "Give a photo a place on the map in its details.",
            icon: .map_pin,
        )
    } else if let person = lib.people.find(x -> x.id == place) {
        ui.EmptyState(
            "No photos of {person.name} yet",
            message: "Photos that name them are kept here.",
            icon: .user,
        )
    } else if place != "library" and place != "timeline" {
        ui.EmptyState(
            "This album is empty",
            message: "Add photos to it from the library.",
            icon: .folder,
        )
    } else {
        ui.EmptyState(
            "Your library is empty",
            message: "Open a photo, or drop pictures on the window, to start your library.",
            icon: .image,
        )
    }
}

/// One photo open large: its picture, what the library knows of it, and what a person does next —
/// the photo after it, the one before, favorite, share and remove.
view viewer(
    lib: Library,
    p: Photo,
    viewing: State<Text>,
    zoom: State<Float>,
    confirming: State<Bool>,
    shared: State<Text>,
    cropping: State<Bool>,
    crop_edges: State<List<Float>>,
    comparing: State<Bool>,
) {
    stack(gap: .related, max: 72rem) {
        // Keep the picture in reach on a phone. Pairs fold together and
        // the same commands remain available from the toolbar's menu.
        ui.Toolbar {
            ui.ToolbarButton("Back", icon: .arrow_left, key: "Escape", priority: 24) {
                on press: set(viewing, "").then(set(cropping, false)).then(set(zoom, 1.0))
            }
            ui.ToolbarSeparator()
            ui.ToolbarButton(
                "Previous",
                icon: .chevron_left,
                key: "ArrowLeft",
                priority: 22,
                enabled: previous_id(lib, p) != p.id,
                description: "This is the first photo",
            ) {
                on press: set(viewing, previous_id(lib, p))
                    .then(set(comparing, false))
                    .then(set(confirming, false))
                    .then(set(shared, ""))
                    .then(set(cropping, false))
                    .then(set(zoom, 1.0))
            }
            ui.ToolbarButton(
                "Next",
                icon: .chevron_right,
                key: "ArrowRight",
                priority: 22,
                joined: true,
                enabled: next_id(lib, p) != p.id,
                description: "This is the last photo",
            ) {
                on press: set(viewing, next_id(lib, p))
                    .then(set(comparing, false))
                    .then(set(confirming, false))
                    .then(set(shared, ""))
                    .then(set(cropping, false))
                    .then(set(zoom, 1.0))
            }
            ui.ToolbarSeparator()
            ui.ToolbarButton("Zoom out", icon: .minus, key: "-", priority: 18) {
                on press: set(zoom, (zoom - 0.25).max(1.0))
            }
            ui.ToolbarButton("Zoom in", icon: .plus, keys: ["+"], priority: 18, joined: true) {
                on press: set(zoom, (zoom + 0.25).min(4.0))
            }
            ui.ToolbarButton("Fit to view", icon: .maximize_2, key: "0", priority: 17) {
                on press: set(zoom, 1.0)
            }
            ui.ToolbarSeparator()
            ui.ToolbarButton("Rotate left", icon: .rotate_ccw, key: "Shift+R", priority: 13) {
                on press: rotate_left(p)
            }
            ui.ToolbarButton(
                "Rotate right",
                icon: .rotate_cw,
                key: "r",
                priority: 13,
                joined: true,
            ) {
                on press: rotate_right(p)
            }
            ui.ToolbarButton("Crop", icon: .crop, key: "c", priority: 16) {
                on press: set(crop_edges, [0.0, 0.0, 1.0, 1.0])
                    .then(set(comparing, false))
                    .then(set(cropping, true))
            }
            ui.ToolbarButton("Describe", icon: .sparkles) {
                on press: describe_photo(lib, p)
            }
            ui.ToolbarButton("Tags", icon: .tag) {
                on press: tag_photo(lib, p)
            }
            ui.ToolbarButton("Read the text", icon: .scan_line) {
                on press: recognize_text(lib, p)
            }
            ui.ToolbarSpacer()
            ui.ToolbarButton(
                if p.favorite { "Remove from favorites" } else { "Favorite" },
                icon: .star,
                key: "f",
                toggled: p.favorite,
                priority: 20,
            ) {
                on press: toggle_favorite(p)
            }
            ui.ToolbarButton("Copy", icon: .copy, key: "Ctrl+C") {
                on press: copy_photo(lib, p)
            }
            ui.ToolbarButton("Save", icon: .download, key: "Ctrl+S", priority: 12) {
                on press: file.save(export_photo(p), name: p.name)
            }
            ui.ToolbarButton("Share", icon: .screen_share, priority: 19) {
                on press: copy_link(lib, p).then(set(shared, photo_link(p)))
            }
            ui.ToolbarButton("Remove", icon: .trash, key: "Delete") {
                on press: set(confirming, true)
            }
        }
        if confirming {
            row(gap: .related, align: .center, wrap: true) {
                ui.Text("Take this photo out of the library?", role: .caption)
                ui.Button("Remove from library", icon: .trash, role: .destructive) {
                    on press: remove(lib, p)
                }
                ui.Button("Cancel") {
                    on press: set(confirming, false)
                }
            }
        }
        if p.picture_state == "waiting" {
            ui.EmptyState(
                "Waiting for the photo",
                message: "It is still arriving from another device.",
                icon: .cloud_download,
            )
            // The bytes arrive from the other device while the person waits: look again.
            every 2s: check_picture(p)
        } else if p.picture_state == "unreadable" {
            ui.EmptyState(
                "Could not open this photo",
                message: "The file is not an image Photos can read.",
                icon: .circle_alert,
                error: true,
            )
            ui.Button("Try again", icon: .refresh) {
                on press: check_picture(p)
            }
        } else if cropping {
            ui.ImageCropEditor(
                shown_picture(p),
                left: crop_edges.at(0) ?? 0.0,
                top: crop_edges.at(1) ?? 0.0,
                right: crop_edges.at(2) ?? 1.0,
                bottom: crop_edges.at(3) ?? 1.0,
                aspect: if space.compact { 1.0 } else { 1.5 },
            ) {
                on change(edges: List<Float>): set(crop_edges, edges)
            }
            row(gap: .related, align: .center, wrap: true) {
                ui.Text("Drag the corners to the part you keep.", role: .caption, secondary: true)
                ui.Button("Apply crop", icon: .check, role: .primary) {
                    on press: set(cropping, false)
                        .then(
                            crop_photo(
                                p,
                                crop_edges.at(0) ?? 0.0,
                                crop_edges.at(1) ?? 0.0,
                                (crop_edges.at(2) ?? 1.0) - (crop_edges.at(0) ?? 0.0),
                                (crop_edges.at(3) ?? 1.0) - (crop_edges.at(1) ?? 0.0),
                            ),
                        )
                }
                ui.Button("Cancel") {
                    on press: set(cropping, false)
                }
            }
        } else {
            if p.edited != "" {
                row(align: .center, wrap: true, gap: .related) {
                    ui.Button("Before", icon: .columns_2, toggled: comparing) {
                        on press: set(comparing, not comparing)
                    }
                    ui.Text(
                        if comparing { "Before the edits" } else { "After the edits" },
                        role: .caption,
                        secondary: true,
                    )
                    ui.Button("Reset edits", icon: .undo_2, role: .destructive) {
                        on press: reset_edits(p).then(set(comparing, false))
                    }
                }
            }
            ui.ImageViewer(
                if comparing and p.edited != "" { p.picture } else { shown_picture(p) },
                alt: p.name,
                aspect: if space.compact { 1.0 } else { 1.5 },
                zoom: zoom,
            )
        }
        if p.captured_at != "" {
            ui.Text(capture_label(p.captured_at), role: .caption, secondary: true)
        }
        if not p.tags.is_empty() {
            row(gap: .related, wrap: true) {
                for t in p.tags {
                    ui.Chip(t, icon: .tag)
                }
            }
        }
        if shared != "" {
            ui.Text(shared, role: .caption, secondary: true)
        }
        details(lib, p)
    }
}

/// An album's photographs, and what the person does to the album itself: rename it, choose its
/// photos, or delete it.
view album_place(
    lib: Library,
    album: Album,
    place: State<Text>,
    viewing: State<Text>,
    selecting: State<Bool>,
    selection: State<List<Text>>,
    confirming: State<Bool>,
    shared: State<Text>,
    comparing: State<Bool>,
    big: Bool,
) {
    stack(gap: .related, fill) {
        row(gap: .related, align: .center, wrap: true) {
            ui.Button("All albums", icon: .arrow_left) {
                on press: set(place, "albums")
            }
            ui.Text(album.name, role: .title)
            ui.Text("{album.photos.len()} photos", role: .caption, secondary: true)
            ui.Button("Edit album", icon: .pencil) {
                on press: start_album_draft(lib, album.id)
            }
        }
        if album.photos.is_empty() {
            ui.EmptyState(
                "This album is empty",
                message: "Edit the album to choose its photos.",
                icon: .folder,
            )
        } else {
            library_grid(
                lib,
                album.id,
                viewing,
                selecting,
                selection,
                confirming,
                shared,
                comparing,
                big,
            )
        }
    }
}

/// The albums the library holds: each row opening the album's photos in this window, and the way
/// to start another.
view albums_page(lib: Library, place: State<Text>, viewing: State<Text>) {
    stack(gap: .related, fill) {
        row(gap: .related, align: .center, wrap: true) {
            ui.Text("{lib.albums.len()} albums", role: .caption, secondary: true)
            ui.Button("New album", icon: .folder_plus) {
                on press: start_album_draft(lib, "")
            }
        }
        if lib.albums.is_empty() {
            ui.EmptyState(
                "No albums yet",
                message: "Create an album, then choose its photos in the library.",
                icon: .folder,
            )
        } else {
            ui.VirtualList(selection_follows_focus: true, fill) {
                on activate(a: Album): set(place, a.id).then(set(viewing, ""))
                for a in lib.albums {
                    ui.ListItem(item: a) {
                        ui.ListRow(
                            title: a.name,
                            secondary: "{a.photos.len()} photos",
                            icon: .folder,
                        )
                    }
                }
            }
        }
    }
}

/// One person the library knows, as a place in this window: their photos, their name to change, and
/// the way back to People or into a merge with another person.
view person_place(
    lib: Library,
    person: Person,
    place: State<Text>,
    viewing: State<Text>,
    selecting: State<Bool>,
    selection: State<List<Text>>,
    confirming: State<Bool>,
    shared: State<Text>,
    comparing: State<Bool>,
    big: Bool,
    merging: State<Bool>,
) {
    state name: Text = person.name
    stack(gap: .related, fill) {
        row(gap: .related, align: .center, wrap: true) {
            ui.Button("Back to People", icon: .arrow_left) {
                on press: set(place, "people").then(set(viewing, ""))
            }
            ui.Text(person.name, role: .title)
            ui.Text("{person.photos.len()} photos", role: .caption, secondary: true)
        }
        row(gap: .related, align: .center, wrap: true) {
            ui.TextInput(bind: name, placeholder: "Name", fill)
            ui.Button("Save name", icon: .check) {
                on press: rename_person(lib, person, name.trim()).then(set(name, person.name))
            }
            ui.Button("Merge person", icon: .users) {
                on press: set(merging, not merging)
            }
        }
        if merging {
            ui.Text(
                "Choose who to merge with. Their photos come together under one name.",
                role: .caption,
                secondary: true,
            )
            row(gap: .related, wrap: true) {
                for other in lib.people {
                    if other.id != person.id {
                        ui.Button(other.name, icon: .users) {
                            on press: merge_people(lib, person, other)
                                .then(set(place, other.id))
                                .then(set(merging, false))
                        }
                    }
                }
            }
        }
        library_grid(lib, place, viewing, selecting, selection, confirming, shared, comparing, big)
    }
}

/// The album the person is choosing photos for: its name, the photos they picked, and the
/// library under them to pick from. The album changes when they save the draft, and not before.
view album_editor(lib: Library, deleting: State<Bool>) {
    if let draft = lib.album_drafts.first() {
        stack(gap: .related, fill) {
            row(gap: .related, align: .center, wrap: true) {
                ui.TextInput(bind: draft.name, title: true, placeholder: "Album name")
                ui.Text("{draft.photos.len()} chosen", role: .caption, secondary: true)
                ui.Button("Save album", icon: .check, role: .primary) {
                    on press: save_album(lib)
                }
                ui.Button("Cancel") {
                    on press: cancel_album_draft(lib)
                }
                if draft.album != "" {
                    ui.Button("Delete album", icon: .trash, role: .destructive) {
                        on press: set(deleting, true)
                    }
                }
            }
            if deleting {
                row(gap: .related, align: .center, wrap: true) {
                    ui.Text("Delete this album? Its photos stay in the library.", role: .caption)
                    ui.Button("Delete", icon: .trash, role: .destructive) {
                        on press: delete_album_draft(lib).then(set(deleting, false))
                    }
                    ui.Button("Keep") {
                        on press: set(deleting, false)
                    }
                }
            }
            ui.Text("Choose the photos for this album.", role: .caption, secondary: true)
            if lib.photos.is_empty() {
                ui.EmptyState(
                    "Your library is empty",
                    message: "Open a photo, or drop pictures on the window, to start your library.",
                    icon: .image,
                )
            } else {
                ui.MediaGrid(size: .small, fill) {
                    for p in lib.photos {
                        ui.MediaCard(
                            p,
                            title: p.name,
                            picture: card_picture(p),
                            selected: draft.photos.contains(p.id),
                        ) {
                            on activate: album_draft_toggle(lib, p)
                        }
                    }
                }
            }
        }
    }
}

/// The library's analysis on this device: how far it has got, the model that read the pictures,
/// the photos it could not read, and the way to try them again. The work is the device's, so this
/// says what its run says and asks it to go on.
view analysis_page(lib: Library) {
    let run = vision.analysis
    stack(gap: .section, max: 72rem) {
        ui.Text(analysis_word(run.phase), role: .title)
        if run.total > 0 {
            ui.Text(
                "{run.completed} of {run.total} finished, {run.failed} failed",
                role: .body,
                secondary: true,
            )
            ui.ProgressBar(run.progress)
        } else if run.phase != "running" and run.phase != "paused" {
            ui.Text(
                if vision.image_model.available {
                    "Find photos by the text, scenes, objects and pets in them. The pictures stay on this device."
                } else { vision.image_model.detail },
                role: .body,
                secondary: true,
            )
        }
        row(gap: .related, align: .center, wrap: true) {
            if run.phase == "running" {
                ui.Button("Pause after this photo", icon: .pause) {
                    on press: vision.pause(vision.analysis)
                }
            } else if run.phase == "paused" {
                ui.Button("Resume", icon: .play) {
                    on press: vision.resume(vision.analysis)
                }
            } else if vision.image_model.available {
                ui.Button("Analyze photos", icon: .sparkles, role: .primary) {
                    on press: vision.start(vision.analysis)
                }
            }
            if run.failed > 0 and run.phase != "running" {
                ui.Button("Retry failed photos", icon: .refresh) {
                    on press: vision.retry(vision.analysis)
                }
            }
        }
        ui.Section("Reading text") {
            ui.MenuButton("Text language: {text_language_label(lib.text_language)}", icon: .globe) {
                for language in text_languages() {
                    ui.MenuItem(text_language_label(language)) {
                        on choose: set_text_language(lib, language)
                    }
                }
            }
        }
        if run.model != "" {
            ui.PropertyList {
                ui.Property("Model", run.model)
                ui.Property("Revision", run.revision.slice(0, 10), copyable: true)
            }
        }
        if not run.failures.is_empty() {
            ui.Text("Needs attention", role: .subheading)
            for failure in run.failures {
                if let p = lib.photos.find(x -> failure.resource.ends_with(x.id)) {
                    ui.ListRow(title: p.name, secondary: failure.reason, icon: .circle_alert) {
                        on activate: open(p)
                    }
                } else {
                    ui.ListRow(
                        title: failure.resource,
                        secondary: failure.reason,
                        icon: .circle_alert,
                    )
                }
            }
        }
    }
}

/// Where the library's analysis stands, as a heading a person reads.
fn analysis_word(phase: Text) -> Text {
    if phase == "running" {
        "Analyzing on this device"
    } else if phase == "paused" {
        "Paused"
    } else if phase == "complete" {
        "Finished"
    } else if phase == "cancelled" { "Stopped" } else { "Ready to analyze" }
}

/// What the library knows of a photo, and what its fields are: its name, when it was taken,
/// its folder, its place and what it shows, the tags and people on it, where it was taken on a
/// map, and the picture as a file to save.
view details_fields(lib: Library, p: Photo) {
    stack(gap: .related) {
        ui.TextInput(bind: p.name, placeholder: "Photo name", title: true)
        row(gap: .related, wrap: true) {
            ui.TextInput(bind: p.captured_at, placeholder: "Captured time", fill)
            ui.TextInput(bind: p.folder, placeholder: "Folder", fill)
        }
        row(gap: .related, wrap: true) {
            ui.TextInput(bind: p.location, placeholder: "Place", fill)
            ui.TextInput(bind: p.description, placeholder: "Description", lines: 2, fill)
        }
        if not p.tags.is_empty() {
            row(gap: .related, wrap: true) {
                for t in p.tags {
                    ui.Chip(t, icon: .tag) {
                        on remove: untag(p, t)
                    }
                }
            }
        }
        if not p.people.is_empty() {
            row(gap: .related, wrap: true) {
                for name in p.people {
                    ui.Chip(name, icon: .user) {
                        on remove: remove_person(lib, p, name)
                    }
                }
            }
        }
        if p.description != "" or not p.objects.is_empty() or not p.pets.is_empty() {
            ui.Section("What it shows") {
                if p.description != "" {
                    text(p.description, role: .body)
                }
                if not p.objects.is_empty() {
                    row(gap: .related, wrap: true) {
                        for word in p.objects {
                            ui.Chip(word, icon: .tag)
                        }
                    }
                }
                if not p.pets.is_empty() {
                    row(gap: .related, wrap: true) {
                        for pet in p.pets {
                            ui.Chip(pet, icon: .paw_print)
                        }
                    }
                }
            }
        }
        ui.Text("Where it was taken", role: .caption, secondary: true)
        ui.Map(
            name: "Where it was taken",
            latitude: p.latitude,
            longitude: p.longitude,
            zoom: 2.0,
            aspect: 1.8,
        ) {
            on at(at: List<Float>): set_place(p, at)
            ui.MapPin(
                name: p.name,
                latitude: p.latitude,
                longitude: p.longitude,
                width: 12,
                height: 12,
            ) {
                ui.Text(p.name)
            }
        }
        row(gap: .related, wrap: true) {
            ui.NumberInput(bind: p.latitude, min: -90.0, max: 90.0, precision: 6, label: "Latitude")
            ui.NumberInput(
                bind: p.longitude,
                min: -180.0,
                max: 180.0,
                precision: 6,
                label: "Longitude",
            )
        }
        if p.recognized != "" {
            ui.Section("Text in the picture") {
                text(p.recognized, role: .reading)
            }
        }
        row(gap: .related, wrap: true) {
            ui.Button("Save photograph", icon: .download) {
                on press: file.save(export_photo(p), name: p.name)
            }
            ui.Button("Analyze", icon: .sparkles) {
                on press: analyze_photo(lib, p)
            }
            ui.Button("Read the text", icon: .scan_line) {
                on press: recognize_text(lib, p)
            }
            ui.Button("Read from file again", icon: .refresh) {
                on press: refresh_imported_metadata(lib, p)
            }
            ui.Button("Copy", icon: .copy) {
                on press: copy_photo(lib, p)
            }
            if p.latitude != 0.0 or p.longitude != 0.0 {
                ui.Button("Clear place", icon: .map_pin) {
                    on press: clear_place(p)
                }
            }
        }
    }
}

/// The details of a photo, with the albums it can join.
view details(lib: Library, p: Photo) {
    details_fields(lib, p)
    if not lib.albums.is_empty() {
        ui.Text("Albums", role: .caption, secondary: true)
        row(gap: .related, wrap: true) {
            for a in lib.albums {
                ui.Button(a.name, toggled: a.photos.contains(p.id)) {
                    on press: album_contains_toggle(a, p)
                }
            }
        }
    }
}

/// A photo's own page, as search, a link or another app opens it.
view photo(p: Photo) {
    state zoom: Float = 1.0
    // Reserve room for the header, margins, caption and touch controls. The viewer
    // fits the original inside this space without stretching or cutting it.
    let width = (space.width - if space.compact { 2.5 } else { 4.0 }).clamp(10.0, 56.0)
    let height = (space.height - 14.0).clamp(12.0, 48.0)
    ui.NavShell(content_kind: .page, title: p.name) {
        actions: {
            ui.Button(
                if p.favorite { "Remove from favorites" } else { "Favorite" },
                icon: .star,
                role: .plain,
                toggled: p.favorite,
                icon_only: true,
            ) {
                on press: toggle_favorite(p)
            }
        }
        content: {
            ui.Scroll(fill_height: true) {
                row(distribute: .center, padding: if space.compact { .sibling } else { .group }) {
                    stack(gap: .related, max: 56rem, fill) {
                        if p.picture_state == "waiting" {
                            ui.EmptyState(
                                "Waiting for the photo",
                                message: "It is still arriving from another device.",
                                icon: .cloud_download,
                            )
                        } else if p.picture_state == "unreadable" {
                            ui.EmptyState(
                                "Could not open this photo",
                                message: "The file is not an image Photos can read.",
                                icon: .circle_alert,
                                error: true,
                            )
                        } else {
                            ui.ImageViewer(
                                shown_picture(p),
                                alt: p.name,
                                aspect: width / height,
                                zoom: zoom,
                            )
                            if p.captured_at != "" {
                                row(distribute: .center) {
                                    ui.Text(
                                        capture_label(p.captured_at),
                                        role: .caption,
                                        secondary: true,
                                    )
                                }
                            }
                            row(distribute: .center, align: .center, gap: .related, wrap: true) {
                                ui.Button("Zoom out", icon: .minus, icon_only: true, role: .plain) {
                                    on press: set(zoom, (zoom - 0.25).max(1.0))
                                }
                                ui.Button("Zoom in", icon: .plus, icon_only: true, role: .plain) {
                                    on press: set(zoom, (zoom + 0.25).min(4.0))
                                }
                                ui.Button("Fit to view", icon: .maximize_2, role: .plain) {
                                    on press: set(zoom, 1.0)
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// One photo in a list: its name, and whether it is a favorite.
view photo_row(p: Photo) {
    ui.ListRow(title: p.name, mark: if p.favorite { .star })
}

/// The photos on their own, as a place shows them: each a card opening beside the list.
view photos(lib: Library) {
    if lib.photos.is_empty() {
        ui.EmptyState("No photos yet", icon: .image)
    } else {
        ui.MediaGrid(size: .small) {
            for p in lib.photos {
                ui.MediaCard(p, title: p.name, picture: card_picture(p), meta: card_state(p)) {
                    on activate: open(p, front: false)
                }
            }
        }
    }
}

/// The library a screenshot shows: a few photographs with a picture carried in its own source, so
/// the page shows pictures with no file to fetch.
scenario "a library" {
    let lib = root Library
    // The library a shot shows is filled once: a session that stages this again, as a page
    // that opens afresh does, finds the photographs it already has rather than a second copy.
    if lib.photos.is_empty() {
        lib.photos.insert(
            Photo(
                name: "Dawn",
                picture: "data:image/webp;base64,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",
                favorite: true,
                captured_at: "2026-06-02T05:30Z",
            ),
        )
        lib.photos.insert(
            Photo(
                name: "Blue hour",
                picture: "data:image/webp;base64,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",
                captured_at: "2026-06-01T05:42Z",
            ),
        )
        lib.photos.insert(
            Photo(
                name: "Dunes",
                picture: "data:image/webp;base64,UklGRoIKAABXRUJQVlA4IHYKAABQQACdASrgAOAAPnk6lUgko7Mvq3X5AmAPCWNu/B14bPB8gHaAPHj+S/4t088hwjOF+l/8vluPLZr+lPrL/gn+F3uHmo89b00f8y+echC83f7D0UXKxgqKbeK/pPg/4Jff/nM8P77X0KX9V4r9Qf+UdQz9i/ZV/bcynS5MR+7br1aU6XF1FlzlmtTozpUWC9bw86+kXgiPXDNanRnSosF5Qhs16lGdKiwXrb9Bwwe29P02RzKJIUSpXnvfFA94IWRBQcoQZFE6cp6X+xelkRiOl2CFbkAo6QCeQChGNX8LbG5u3aq7VuDmU17fJnUCntTM8vnAvh+JoYyvPaU6BGbg7YSISJFMFUlBxGEm6SiAVDcT4dj9q/WMrXB2XVHlFM+oV9CAxMuqxuliO9LTY4bmRaDoHdcxWmQPno4iuuFEcYzyrjjmCRlpkodnmYgqmXUYGj9kkD4W4tB89+mvzDhugkvhB9jnQ+XrbjWMtp43U+7kzTM+pgYGmDeZyKh7GyllIEBuWkBWb1oSapxpSmkjZUkL5SYh55ixUpT6RgfelCV8KoSVUk4sJSH3+8hWE2wJvx8JXNX9aE6H8dSOS3jRtuckmdY2F36WP2+4os5valw14JwT9uss9NqKjLiMGluAKfKlc4z58f4idOG50e3S1iPn3YeNlY3TCMefGfYkT0xiGkwc8sfq2tggAPDnOnvFrUwV/oU63RMd82FWkyJWsieErWRPCWJLijg4NTxY0zT3f61vGSS1r98l6sw0B5WYaA8rkNWM50PhaMXBpBroZuwhfJ+R6l/yLna4ZKYLBv+9Wbe4zjuIlotL0evO7/7WZSJLyzPLEfAGjvCpo2okMJJq80ED5gXqTX640lKmJ1HF/roTHb8KzOlF85nC+rbCvLm1amKTLJZ4DUAcGp/kbNVb5sxH+S+AatsLbkjATzB9IMjBQv2wqdqshSfyVZgv7h0SqVzcnhv3ElAFjOfGGHJlRIisLE3dtSCVLlnJXZvDFN+H76dL3gO3D639oXB+E3xpQL0SZV12ILh9UJd5czcwVvUmOpj80o8h4oiGSIkZbrncoUXyaKkqS/+pVEDrldbAB97U51gDe/Cf2q+TR7Vpv5PfkxDnNnMVytSgvxk2ojIT93gUsnxQxqe1G8+jNANiC/wPifT+YuZp+yu3VQ72dJJEkksFKD9e6xo3rPNRv4ay6QhtceRiFD89Q0qrVhzYYwEbLAHZYhWZ88DIFXJpPm6ON0TuadM3U7xu8igxtLqn9PRb9zE1uLfb0rc8j9PI8ovklWSye+59gCuDx3uLgmvpzypbLNJ9UdA+uH77rfx6eRgIPoR4lvPwPwGQ0YecycbzlvkGvlWg8FeCX4GTGIBid7K93aY6g04euGjc6SFf7Kf4XbdkROHs25+KNNZA9ytRIHVaANZfUmxqRomzDYdWzttiLtJD65ABfjNsjF+rk9uxT41TSU1QQGXAwg5um07Hzun1sArQvy5suQKYGQTES7QleU/3dC5aZ2tBPe7eTfCO4S8iKo7D3Clcf5NXz/yrdneLnGPSu1XzYlRFhvn1kH691j+wQQAMXXwTLPuSwRPYMf7l59gEq7QM2dNfnhllBWkHVc48vIo7YJo9y1RB7Z4mLELw/5IQnEyfhp9SKxNudx8lTYC2aZAEsakhp5hCrP7zFFXWGNbOFuXX2i63ZquYXYK+lFo/ni5OapIjvIXEW/RG+PsZr+WMjVUUr/3hPgZVf9UTssJjTuDHmdyPXSCRwHtbF8f02BuZRHmiLSP6xLATO6jDv+EHStS6hlU+PCxs3IwHemUnUpbnisu3Keplu7U/PFK+GxTQsxl/JOE2THfz3k8ccB0jh6MIA5JJ0HnFTAD8JJIl2Bh6FE6pi6JG6qpGKBQqLcGEYSg9RClQmGVdQxFWDymsU67jjvb1XVazn/uFXJ7prUNrU9ovhKb+RpesGF8vJ1s+BZ8RXAIivqxUAPBq+nK1FJjc/utNYnU0O+cpd3nKWgZ6aeiMT7Mzpiu21QRGDF7P0G6mvefCFD7d7cJoIcHCdlIpOwh+KJVLrN2ehVBSx9g0DC8Ui7lqXlfYUehfQCnyTPYM0RhB/6lJvkJSJUu5QGWCqjnjprY6T+fcO2mt6lIOKUfR5OtC+VYRp7Y0+hVBR29fu6ihDdmBWPQPJL3g2w8UXPzF2h+lev6PBQCfOpVvt3A9E2aBLkzetEatwqnszkTeLhiOD5qUnRs9PD0A1zWeiqunqVx+H/PgxWlrYLyeWjshcqHNVhmNIbYX0ViYJboNlmqmbt/nqf64acGYG2e+ZmOZfW5uqh07x24t7g6QGXwO5lvnLn3LS1TeyuBKP/iB5fohRIYWJgzuFRfXUBbkHV/6exzCFC33rlYNX/TP6kDgAAaXFMAHRdqjjFIZ3WHmTG+dKg0klZ2VhfdF8JmZz6MWaLLvhLi5ToPmqVonZJeZK6F/bolsXIKJdyMhPyzG7oYosRKrsPwBTSKJI1w+tviNerNRLbO5ttyUQAgWHUlsPks/QRNbvyyIcX09aaU1rSRC3fA7wixwJOIOr8x06kI88ah1ZreDlXTP6yJ7cGJOQDBODVv8gLp5LSEN05XUGMqw1DMrg/evaQy9aOcY9MF7rWMgEoaiKjGUYh2XXoL53FfsQrt4wKI8aLuDsfuJwx1F27T9nrirlBOgV9UzEtzOirQzrfMYp8ha/Y1HTfITaxq3vqE1tge6ihDB77UboYPDtabm8S27nhHwG8K+x/3Y1qaj2d5LqFSTsHdSRVddeHEpDZWfhLJX75Mfj7T1x4iFc2W+hOdBm3R5FMcTTYXZjuGoyfX9go3KewIkSi4aJ1ZBuK8bn1Ckz68juLFtZzDzNEuVOJBAX2Rp1VNSYG0mRJ1zB4DAKNraVC09Mt4EqcIDTua6J7LVBy0dmpdOSPm3IIO2XX0PMEHiWp/muZc5sH0YVlBhNmYU2LRR169kZ1R4iXSyVicoFe5aDAQXgr5QNffD4h0LvmQsO+eybJHzksGJ8lvc1jZG0iZMR6SoCKHsajnXnaqMPAymEnBmG2ho4NjPTKcpctPLknw2nVcVs7ePr7iogIKpUZ7thBNuU4m+Td5dyVGmikGTZhfiVW7APPz/hYCA+u8fqUuLmHGrf8hMTv51UYsSBP/MDXadEiaGjOdNqJzkCJy3RqZuQPA5aDUWKjOBo6mDVZIw8uZfuydTAXqYCzGGiz4UaFCIyPqL524SCQ+RYpp0d49Vpnw6DQDQtrQsIi3Z0wFSjeGSbRxqm0VotCerwXJP5Pt2EVrWfHzMBNEa7nknvRPfH7d04WIGBuxHmwaUDpher9jfJHxp20gnIdJflK3RvhWAJk/wN9oFeY4nCxFmuZMcEe2I8Sbzaf9TWhHQ4rLRj70NY+XzfSsi9fb7YEYkplDkyjuo8nePn0B80MnkKPzuwGqIKWaGehcAessTITXpVNhveRR7LTCymK60MxV6t7FQgSch0VhjyRiGHDX3xlZ5kPY09wn79eSaoXzVQCKKihz+mNvhQwwHVxFm/R6I6Do4QtHxaIw26qxTNsaaO8AAAA==",
                captured_at: "2026-05-30T17:10Z",
            ),
        )
        lib.photos.insert(
            Photo(
                name: "Pines in fog",
                picture: "data:image/webp;base64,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",
                captured_at: "2026-05-29T07:15Z",
            ),
        )
    }
}
