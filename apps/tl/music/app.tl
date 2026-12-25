app so.tilo.music "Music" (
    icon: .music,
    category: .multimedia,
    tagline: "The music on your devices, and the catalogues that have more",
    keywords: ["music", "musik", "song", "songs", "titel", "track", "tracks", "album", "alben", "artist", "artists", "künstler", "kuenstler", "playlist", "playlists", "wiedergabe", "player", "audio", "listen", "hören", "hoeren", "spotify", "youtube music", "lyrics", "songtext", "liedtext", "mp3", "itunes", "apple music", "rhythmbox", "elisa", "groove music", "music player", "musikplayer", "musikwiedergabe", "wiedergabeliste", "musikspieler", "lieblingslieder", "lieder"],
    schemes: "music",
)

use so.tilo.playback as playback

/// A song: one the person opened from a device, or one the catalogue named. The music origin
/// keeps the catalogue's own fields in step; what the person did with the song, that they like
/// it, that they kept it offline, is theirs, and no answer writes over it.
type Track (origin: music.track, title: title, untitled: "Unknown song") {
    key: Text
    title: Text
    artist: Text = ""
    artist_key: Text = ""
    album: Text = ""
    album_key: Text = ""
    /// How long it runs, in seconds; 0 until the player or the catalogue says.
    seconds: Int = 0
    plays: Int = 0
    cover: Text = ""
    /// The search that found it, so a query's rows are its own.
    found_for: Text = ""
    /// Where the bytes play from, as the catalogue answered.
    stream: Text = ""
    /// Where kept bytes are, as this device holds them (`tilo-blob://…`); empty until kept.
    offline: Text = ""
    /// Its words, as LRC; `lyrics_state` says whether they are timed.
    lyrics: Text = ""
    lyrics_state: Text = ""
    liked: Bool = false

    search {
        filter liked (icon: .heart)
        sort title a_z
    }
}

/// An album the catalogue named.
type Album (origin: music.album, title: title, untitled: "Unknown album") {
    key: Text
    title: Text
    artist: Text = ""
    artist_key: Text = ""
    year: Int = 0
    /// `album`, `single`, `ep` or `release`.
    release_kind: Text = ""
    cover: Text = ""
    found_for: Text = ""
    /// Whether the person keeps it in their library.
    in_library: Bool = false

    search {
        filter in_library (icon: .bookmark)
    }
}

/// An artist the catalogue named.
type Artist (origin: music.artist, title: name, untitled: "Unknown artist") {
    key: Text
    name: Text
    subscribers: Int = 0
    avatar: Text = ""
    found_for: Text = ""
    followed: Bool = false
    /// The kinds of music the catalogue calls theirs: empty where it names none, as YouTube
    /// Music names none.
    genres: List<Text>

    search {
        filter followed (icon: .bell)
    }
}

/// A playlist the catalogue publishes.
type Playlist (origin: music.playlist, title: title, untitled: "Untitled playlist") {
    key: Text
    title: Text
    subtitle: Text = ""
    track_count: Int = 0
    cover: Text = ""
    found_for: Text = ""
    /// What the playlist says about itself; empty when it says nothing.
    description: Text = ""
}

/// A place Spotify plays on: a phone, a computer, a speaker or the person's browser. What plays
/// can be moved to it, and steered while it is there.
type SpotifyDevice (origin: music.device, title: name, untitled: "Unknown device") {
    /// The device's id, as Spotify names it.
    key: Text
    name: Text
    /// `computer`, `smartphone`, `speaker`, `tv`, `cast` or another Spotify names.
    kind: Text = ""
    /// Whether what plays plays here.
    active: Bool = false
    /// How loud it is, `0..=100`, when Spotify says.
    volume: Int = 0
}

/// A song in what plays next on Spotify, in its own order: a snapshot the person refreshes,
/// never a queue this app edits.
type SpotifyQueueItem (origin: music.spotify_queue, untitled: "Unknown song") {
    /// The song's Spotify address, which is what playing it asks for.
    key: Text
    title: Text
    artist: Text = ""
    album: Text = ""
    cover: Text = ""
    seconds: Int = 0
}

/// One titled section of the catalogue's home page.
type Section (origin: music.section, untitled: "Section") {
    key: Text
    title: Text
    order: Int = 0
}

/// One row of the home page: what the catalogue suggests, under the section it put it in.
type Suggestion (origin: music.suggestion, untitled: "Suggestion") {
    key: Text
    section: Text = ""
    /// What the row names: `track`, `album`, `artist` or `playlist`.
    kind: Text = ""
    /// The key of the thing it names.
    target: Text = ""
    title: Text = ""
    subtitle: Text = ""
    cover: Text = ""
}

/// A playlist the person made: their songs, in their order, with a cover they chose. Its songs
/// are the shared session's items, so a mixtape plays through the same queue as everything else.
type Mixtape (untitled: "New playlist") {
    name: Text
    tracks: Collection<playback.Item>
    cover: Text = ""
    /// What the playlist says about itself, for a reader.
    description: Text = ""
    /// The Spotify playlist it is, once the person's catalogue is Spotify: every song added
    /// here is added there, and its name and description are kept in step.
    spotify: Text = ""

    search {
        sort name a_z
    }
}

/// What the person likes and what the recommendations may draw on, shared by the workspace.
///
/// A suggestion is derived from the library alone: a song the person liked, an album they kept,
/// an artist they follow. There is no listening history and no request to a catalogue, so what
/// the person listens to elsewhere never shapes what is suggested here.
type Taste {
    /// Ask for more by the artists followed.
    followed_artists: Bool = true
    /// Ask for other songs by an artist the person liked a song of.
    liked_songs: Bool = true
    /// Ask for other songs from an album the person kept.
    saved_albums: Bool = true
    /// Ask for songs by artists whose kind of music is one the person already listens to.
    similar_artists: Bool = true
    /// Artists the person said to leave out.
    dismissed: Set<Text>
    /// Artists the person said to bring more of: their songs come first.
    preferred: Set<Text>
    /// Songs the person hid from the suggestions.
    hidden: Set<Text>
}

/// One song played in this library, kept in listening order so the person can jump back to it.
type PlayHistoryEntry (title: title) {
    track_id: Text
    title: Text
    artist: Text
    cover: Text = ""
    played_at: Time
}

/// The workspace's music: the songs and the catalogue's pages, what the person made, what they
/// like, what plays, and how the catalogue's fetch stands.
type Library (title: name) {
    name: Text = "Music"
    tracks: Collection<Track>
    albums: Collection<Album>
    artists: Collection<Artist>
    playlists: Collection<Playlist>
    suggestions: Collection<Suggestion>
    sections: Collection<Section>
    mixtapes: Collection<Mixtape>
    history: Collection<PlayHistoryEntry>
    taste: Taste
    /// Playback speed multiplier between 0.5 and 2.0.
    playback_rate: Float = 1.0
    /// Equalizer preset: `flat`, `bass_boost`, `vocal`, `acoustic`, `electronic`, or `late_night`.
    eq_preset: Text = "flat"
    /// What plays, and where it stands: the shared session Music and Video keep, once this app
    /// played. The player and the shell's live card read the same record.
    playing: Option<playback.Playback>
    /// Every session this app made, kept as the resources they are; `playing` names the one.
    sessions: Collection<playback.Playback>
    /// The places Spotify plays on, and the person's sign-in to it.
    devices: Collection<SpotifyDevice>
    /// What plays next on Spotify, as its own queue had it when last read.
    spotify_queue: Collection<SpotifyQueueItem>
    /// `off`, `connecting`, `connected`, `expired` or `trouble`.
    spotify_state: Text = "off"
    spotify_account: Text = ""
    /// `premium`, `free`, `open` or empty, as Spotify says.
    spotify_product: Text = ""
    spotify_trouble: Text = ""
    /// The page the person signs in on, while `spotify_state` says `connecting`.
    connect_url: Text = ""
    /// The device Spotify plays on, as its key; empty when nothing does.
    spotify_active: Text = ""
    /// What plays there, as people read it.
    spotify_now: Text = ""
    spotify_playing: Bool = false
    /// Where the next page of each of the person's Spotify collections starts; 0 is none.
    spotify_next_tracks: Int = 0
    spotify_next_albums: Int = 0
    spotify_next_playlists: Int = 0
    spotify_next_artists: Int = 0
    /// `youtube`, `spotify` or `off`: which catalogue the app asks.
    catalogue: Text = "youtube"
    /// What the catalogue's last fetch is doing, and why it failed.
    search_state: Text = ""
    search_trouble: Text = ""
    home_state: Text = ""
    home_trouble: Text = ""
    trouble: Text = ""
    /// Why the player stopped on the song it plays, in the engine's words, and where it stopped,
    /// in seconds: the notice names the place and continues from it.
    player_trouble: Text = ""
    player_at: Float = 0.0
    /// The song whose stream was asked for again by itself after it stopped partway: a second
    /// stop of it is told to the person rather than retried without end.
    player_retried: Text = ""
    online: Bool = true
}

root library: Library

/// What the library starts with: the recommendations' switches on. The session is made the
/// first time something plays, so an empty library opens on its catalogue and no player.
initial action start(lib: Library) {
    lib.taste = Taste()
}

/// The session this app plays through: the one it has, or one made now. It is kept both in
/// `playing`, which a view reads, and in `sessions`, so the record is a resource of its own.
action session(lib: Library) -> playback.Playback {
    if let held = lib.playing {
        return held
    }
    let made = lib.sessions.insert(playback.Playback())
    lib.playing = .some(made)
    made
}

default view library for Library

default view track for Track

row view song_result for Track

row view playlist_result for Playlist

place view songs for Library

default view album for Album

default view artist for Artist

default view playlist for Playlist

default view mixtape for Mixtape

default view device for SpotifyDevice

/// The app's window: the places of the library, the songs, the catalogue's pages, and the
/// player under them.
fn place_title(place: Text) -> Text {
    if place == "now_playing" {
        "Now playing"
    } else if place == "home" {
        "Home"
    } else if place == "search" {
        "Search"
    } else if place == "queue" {
        "Queue"
    } else if place == "songs" {
        "Songs"
    } else if place == "albums" {
        "Albums"
    } else if place == "artists" {
        "Artists"
    } else if place == "playlists" {
        "Catalogue playlists"
    } else if place == "mixtapes" {
        "Mixtapes"
    } else if place == "liked" {
        "Liked"
    } else if place == "downloads" {
        "Downloads"
    } else if place == "recommendations" { "Recommendations" } else { "Music" }
}

view library(lib: Library) {
    state place: Text = "home"
    // Keep the song visible while browsing. When it has Home to itself,
    // the cover and title above the player take over that job.
    let featured = place == "home"
        and lib.suggestions.is_empty()
        and lib.tracks.len() == 1
        and if let p = lib.playing {
            p.track != "" and lib.tracks.any(t -> t.id == p.track)
        } else { false }
    let cover_side = (space.height * 13.0 - 378.0).clamp(128.0, 408.0).min(space.width * 11.0)
    let downloads = lib.tracks.filter(t -> t.offline != "")
    let liked = lib.tracks.filter(.liked)
    let queued_count = if let p = lib.playing { p.queue.len() } else { 0 }
    ui.NavShell(
        content_kind: .list,
        content_key: place,
        title: place_title(place),
        sidebar_title: "Music",
    ) {
        sidebar: {
            ui.NavList(selected: place) {
                ui.NavItem("now_playing", "Now playing", icon: .disc_3) {
                    on select: set(place, "now_playing")
                }
                ui.NavItem("home", "Home", icon: .home) {
                    on select: set(place, "home")
                }
                ui.NavItem("search", "Search", icon: .search) {
                    on select: set(place, "search")
                }
                ui.NavItem("queue", "Queue", icon: .list_music, count: queued_count) {
                    on select: set(place, "queue")
                }
                ui.NavItem("songs", "Songs", icon: .music, count: lib.tracks.len()) {
                    on select: set(place, "songs")
                }
                ui.NavItem("albums", "Albums", icon: .disc_3, count: lib.albums.len()) {
                    on select: set(place, "albums")
                }
                ui.NavItem("artists", "Artists", icon: .users, count: lib.artists.len()) {
                    on select: set(place, "artists")
                }
                ui.NavItem(
                    "playlists",
                    "Catalogue playlists",
                    icon: .list,
                    count: lib.playlists.len(),
                ) {
                    on select: set(place, "playlists")
                }
                ui.NavSection("Yours", collapsible: true) {
                    ui.NavItem(
                        "mixtapes",
                        "Mixtapes",
                        icon: .list_music,
                        count: lib.mixtapes.len(),
                    ) {
                        on select: set(place, "mixtapes")
                    }
                    ui.NavItem("liked", "Liked", icon: .heart, count: liked.len()) {
                        on select: set(place, "liked")
                    }
                    ui.NavItem("downloads", "Downloads", icon: .download, count: downloads.len()) {
                        on select: set(place, "downloads")
                    }
                    ui.NavItem("taste", "Recommendations", icon: .sparkles) {
                        on select: set(place, "taste")
                    }
                }
            }
        }
        band: {
            band(lib, place, featured)
        }
        actions: {
            ui.SearchButton()
            ui.MenuButton("Source: {catalogue_label(lib.catalogue)}", icon: .radio) {
                ui.MenuItem("YouTube Music", checked: lib.catalogue == "youtube") {
                    on choose: set_catalogue(lib, "youtube")
                }
                ui.MenuItem("Spotify", checked: lib.catalogue == "spotify") {
                    on choose: set_catalogue(lib, "spotify")
                }
                ui.MenuItem("Local files only", checked: lib.catalogue == "off") {
                    on choose: set_catalogue(lib, "off")
                }
            }
            if place != "home" {
                ui.Button("Add audio file", icon: .file_plus) {
                    on press: file.choose(open_audio_file(lib), accept: audio_kinds())
                }
            }
            std.header
        }
        content: {
            scroll {
                page(full) {
                    std.service_banner(
                        catalogue_label(lib.catalogue),
                        lib.online,
                        lib.trouble,
                        retry: refresh(lib),
                    )
                    if place == "now_playing" {
                        now_playing_page(lib)
                    } else if place == "queue" {
                        queue_page(lib)
                    } else if place == "search" {
                        search_page(lib)
                    } else if place == "songs" {
                        track_list(lib, lib.tracks.sort_by(.title, asc), "")
                    } else if place == "albums" {
                        album_grid(lib, lib.albums.sort_by(.title, asc))
                    } else if place == "artists" {
                        artist_grid(lib, lib.artists.sort_by(.name, asc))
                    } else if place == "playlists" {
                        catalogue_playlists(lib)
                    } else if place == "mixtapes" {
                        mixtape_list(lib)
                    } else if place == "liked" {
                        track_list(lib, liked.sort_by(.title, asc), "Nothing liked yet")
                    } else if place == "downloads" {
                        track_list(lib, downloads, "Nothing kept for offline")
                    } else if place == "taste" {
                        taste_page(lib)
                    } else {
                        home_page(lib, featured, cover_side)
                    }
                }
            }
        }
    }
}

/// The player: what plays, and the controls that steer it. Its source is the kept bytes where
/// the song is kept offline and the catalogue's stream otherwise; the band plays it on the
/// window's engine, so its place and length are the sound's own. Under it, a stream its source
/// stopped serving partway through says where it stopped, and one press continues it there.
view band(lib: Library, place: Text, featured: Bool) {
    let stopped = clock(lib.player_at.max(0.0).to_int())
    stack(fill, gap: .tight) {
        if let p = lib.playing {
            ui.MediaTransport(
                controls_only: featured,
                title: if p.title == "" { "Nothing playing" } else { p.title },
                subtitle: if lib.player_trouble != "" { lib.player_trouble } else { p.artist },
                error: lib.player_trouble != "",
                art: p.cover,
                art_name: p.title,
                playing: p.state == .playing,
                idle: p.track == "",
                position: p.at,
                duration: p.length,
                volume: p.volume,
                shuffle: p.shuffle,
                repeat: if p.repeat == "all" {
                    .all
                } else if p.repeat == "one" { .one } else { .off },
                liked: if let s = lib.tracks.find(t -> t.id == p.track) {
                    s.liked
                } else { false },
                lyrics: place == "now_playing",
                queue: place == "queue",
                source: playing_source(lib, p),
                fill,
            ) {
                on act_play_pause: playback.toggle(p)
                on act_previous: playback.previous(p)
                on act_next: playback.next(p)
                on act_shuffle: playback.shuffle_toggle(p)
                on act_repeat: playback.cycle_repeat(p)
                on act_like: like_playing(
                    p,
                    liked: not (lib.tracks.find(t -> t.id == p.track)?.liked ?? false),
                )
                on act_mute: playback.mute(p)
                on act_seek(place: Float): playback.seek(p, place: place)
                on act_volume(place: Float): playback.set_volume(p, level: place)
                on act_queue: open(p, view: queue)
                on act_lyrics: open(p, view: lyrics)
                on ended: playback.next(p)
                on progress(share: Float): playback.set_share(p, share).then(follow_stream(lib, p))
                on length(seconds: Float): playback.set_length(p, seconds)
                on fail(reason: Text, at: Float): note_failure(lib, reason: reason, at: at)
            }
        } else {
            ui.MediaTransport(title: "Nothing playing", idle: true, queue: false, fill)
        }
        if lib.player_trouble != "" {
            ui.Banner(
                if lib.player_at > 0.0 {
                    "The stream stopped at {stopped}"
                } else { "This song won't play here" },
                message: lib.player_trouble,
                kind: .warning,
                action: "Try again",
            ) {
                on act: retry_stream(lib)
            }
        }
    }
}

/// A track can be different from the one playing in the window's band.
view track(tr: Track) {
    let lib = root Library
    // Keep the title at full width when larger type leaves too little beside the cover.
    let short = space.height < 46.0 and space.width >= 24.0
    let side = (space.height * 12.0 - 362.0).clamp(96.0, 320.0).min(space.width * 10.0)
    let playing = now_playing(lib) == tr.id
    let progress = if let p = lib.playing { track_progress(p) } else { 0.0 }
    let seconds = track_seconds(lib, tr)
    std.page(tr) {
        header: {
            button(play_song(tr)) as play_song
            button(keep_offline(tr)) as keep_song
            button(like(tr)) as like_song
        }
        stack(fill, gap: .group) {
            if not short {
                row(distribute: .center) {
                    record_cover(tr.cover, tr.title, playing, side: side, progress: progress)
                }
            }
            row(gap: .sibling, align: .center, distribute: .center) {
                if short {
                    record_cover(tr.cover, tr.title, playing, side: 72.0, progress: progress)
                }
                stack(gap: .tight, align: if short { .start } else { .center }, fill) {
                    text(tr.title, role: .title)
                    if tr.artist != "" {
                        text(tr.artist, role: .body, secondary: true)
                    }
                    ui.Facts {
                        if tr.album != "" {
                            ui.Fact(tr.album, icon: .disc_3)
                        }
                        if seconds > 0 {
                            ui.Fact(clock(seconds), icon: .clock)
                        }
                        if tr.offline != "" {
                            ui.Fact("Kept offline", icon: .download)
                        }
                    }
                }
            }
            row(gap: .related, wrap: true, distribute: .center) {
                ui.Button("Add to queue", icon: .list) {
                    on press: add_to_queue(lib, tr)
                }
                ui.Button("Play next", icon: .forward) {
                    on press: play_next(lib, tr)
                }
                if tr.lyrics == "" {
                    ui.Button("Find lyrics", icon: .quote, role: .plain) {
                        on press: find_lyrics(tr)
                    }
                }
                if not lib.mixtapes.is_empty() {
                    ui.MenuButton("Add to mixtape", icon: .list_music) {
                        for m in lib.mixtapes {
                            ui.MenuItem(m.name) {
                                on choose: mixtape_add(m, tr)
                            }
                        }
                    }
                }
                if tr.offline != "" {
                    ui.Button("Remove download", icon: .trash) {
                        on press: remove_offline(tr)
                    }
                }
                if lib.catalogue == "spotify"
                    and lib.spotify_state == "connected"
                    and tr.stream.starts_with("spotify:") {
                    ui.Button("Add to Spotify's queue", icon: .forward) {
                        on press: queue_on_spotify(lib, tr)
                    }
                }
            }
        }
        if tr.lyrics != "" {
            ui.Section("Lyrics") {
                text(tr.lyrics, role: .reading)
            }
        }
    }
}

/// An album's page: its songs, played from the top.
view album(a: Album) {
    let lib = root Library
    let songs = lib.tracks.filter(t -> t.album_key == a.key)
    std.page(a) {
        header: {
            button(play_album(a)) as play_album_button
            button(save_album(a)) as save_album_button
        }
        stack(gap: .related) {
            text(a.title, role: .title)
            text(a.artist, role: .subheading)
            track_list(lib, songs, "This album has no songs yet")
        }
    }
}

/// An artist's page: their songs and their albums.
view artist(a: Artist) {
    let lib = root Library
    let songs = lib.tracks.filter(t -> t.artist_key == a.key)
    let albums = lib.albums.filter(x -> x.artist_key == a.key)
    std.page(a) {
        header: {
            button(follow_artist(a)) as follow_artist_button
            ui.Button(
                "More of this artist",
                icon: .sparkles,
                toggled: lib.taste.preferred.contains(a.key),
            ) {
                on press: prefer_artist(lib, a)
            }
            ui.Button("Not this artist", icon: .ban, toggled: lib.taste.dismissed.contains(a.key)) {
                on press: dismiss_artist(lib, a)
            }
            button(refresh_artist(a)) as refresh_button
        }
        stack(gap: .related) {
            text(a.name, role: .title)
            if a.subscribers > 0 {
                text(listeners(a.subscribers), role: .caption, secondary: true)
            }
            ui.Section("Songs") {
                track_list(lib, songs, "This artist has no songs yet")
            }
            if not a.genres.is_empty() {
                ui.Facts {
                    for g in a.genres.take(4) {
                        ui.Fact(g, icon: .music)
                    }
                }
            }
            ui.Section("Albums") {
                album_grid(lib, albums)
            }
            let kindred = similar_artists(lib, a)
            if not kindred.is_empty() {
                ui.Section("Artists like them") {
                    artist_grid(lib, kindred)
                }
            }
        }
    }
}

/// A catalogue playlist's page: what it says about itself, and its songs, played from the top.
view playlist(pl: Playlist) {
    let lib = root Library
    let songs = lib.tracks.filter(t -> t.found_for == pl.found_for)
    std.page(pl) {
        header: {
            button(open_playlist(pl)) as refresh_button
        }
        stack(gap: .related) {
            text(pl.title, role: .title)
            text(pl.subtitle, role: .subheading)
            if pl.description != "" {
                text(pl.description, role: .caption, secondary: true)
            }
            if pl.key.starts_with("spotify:") {
                text(
                    "Only the owner can rename this playlist. Adding or removing songs requires owner or collaborator access.",
                    role: .caption,
                    secondary: true,
                )
                ui.Button(
                    "Remove Spotify playlist from your library",
                    icon: .trash,
                    role: .destructive,
                ) {
                    on press: unsave_playlist(lib, pl)
                }
            }
            track_list(lib, songs, "This playlist has no songs yet")
        }
    }
}

/// A place Spotify plays on: what it is, and the way to move what plays there.
view device(d: SpotifyDevice) {
    let lib = root Library
    std.page(d) {
        header: {
            ui.Button(
                if d.active { "Playing here" } else { "Play here" },
                icon: .play,
                toggled: d.active,
            ) {
                on press: transfer_playback(lib, d)
            }
        }
        stack(gap: .related) {
            text(d.name, role: .title)
            text(device_line(d), role: .subheading)
        }
    }
}

/// A mixtape's page: the person's own songs, in their order, and what it is called and says
/// about itself, at Spotify too when it is a Spotify playlist.
view mixtape(m: Mixtape) {
    state typed: Text = m.name
    state about: Text = m.description
    let lib = root Library
    let playing = now_playing(lib)
    let seconds = m.tracks.map(item -> item.length.to_int()).sum()
    let side = if space.compact { 72.0 } else { 112.0 }
    std.page(m) {
        header: {
            if not m.tracks.is_empty() {
                ui.Button("Play", icon: .play, role: .primary, icon_only: space.compact) {
                    on press: play_mixtape(m)
                }
            }
            ui.Button("Cover", icon: .image) {
                on press: file.choose(
                    pick_cover(m),
                    accept: ["image/png", "image/jpeg", "image/webp"],
                )
            }
        }
        ui.DropTarget {
            on drop(song: Track): mixtape_add_dropped(m, song)
            stack(gap: .related) {
                row(gap: .sibling, align: .center, wrap: true) {
                    let art = mixtape_covers(m)
                    if art.len() == 4 {
                        stack(gap: .none) {
                            for pair in [0, 2] {
                                row(gap: .none) {
                                    for tile in [pair, pair + 1] {
                                        record_cover(
                                            art.at(tile) ?? "",
                                            m.name,
                                            false,
                                            side: side / 2.0,
                                        )
                                    }
                                }
                            }
                        }
                    } else {
                        record_cover(
                            art.first() ?? "",
                            m.name,
                            m.tracks.any(item -> item.ref == playing),
                            side: side,
                        )
                    }
                    stack(fill, min: 8rem, gap: .tight) {
                        text(m.name, role: .title)
                        ui.Facts {
                            ui.Fact(count_text(m.tracks.len()), icon: .music)
                            if seconds > 0 {
                                ui.Fact(clock(seconds), icon: .clock)
                            }
                            if m.spotify != "" {
                                ui.Fact("On Spotify", icon: .radio)
                            }
                        }
                    }
                }
                if m.description != "" {
                    text(m.description, secondary: true)
                }
                ui.DisclosureRow("Edit playlist", dense: true) {
                    row(gap: .tight, align: .center, wrap: true) {
                        ui.TextInput(bind: typed, placeholder: "Playlist name", fill, min: 8rem) {
                            on submit: rename_mixtape(m, typed)
                        }
                        ui.Button("Rename", icon: .check, icon_only: space.compact) {
                            on press: rename_mixtape(m, typed)
                        }
                    }
                    row(gap: .tight, align: .center, wrap: true) {
                        ui.TextInput(
                            bind: about,
                            placeholder: "Add playlist description",
                            lines: 2,
                            fill,
                            min: 8rem,
                        ) {
                            on submit: describe_mixtape(m, about)
                        }
                        ui.Button("Save description", icon: .check, icon_only: space.compact) {
                            on press: describe_mixtape(m, about)
                        }
                    }
                }
                if m.tracks.is_empty() {
                    ui.EmptyState(
                        "Add songs to this playlist",
                        icon: .music,
                        message: "Drag songs here or add them from Now playing.",
                        inline: true,
                    )
                } else {
                    // The stored queue entries already have the display fields.
                    // Resolve a live track only when a person acts on one.
                    ui.VirtualList(selection_follows_focus: true, in_column: false) {
                        on activate(item: playback.Item): play_mixtape_item(m, item)
                        for item in m.tracks {
                            ui.ListItem(item: item) {
                                row(gap: .tight, align: .center) {
                                    stack(fill) {
                                        ui.DragSource(
                                            "tl:so.tilo.music:{item.ref}",
                                            title: item.title,
                                        ) {
                                            ui.ListRow(
                                                title: item.title,
                                                wrap_title: true,
                                                secondary: item.artist,
                                                meta: if item.length > 0.0 {
                                                    clock(item.length.to_int())
                                                },
                                                icon: if playing == item.ref {
                                                    .speaker
                                                } else { .music },
                                            )
                                        }
                                    }
                                    ui.Button(
                                        "Remove from playlist",
                                        icon: .trash,
                                        icon_only: true,
                                        role: .plain,
                                    ) {
                                        on press: remove_mixtape_item(m, item)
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

/// The same light crosses each groove on opposite sides of the record.
fn groove(radius: Float) -> List<ui.Shape> {
    [
        ui.Shape.arc(
            cx: 0.44,
            cy: 0.5,
            radius: radius,
            from: 0.0,
            to: 1.0,
            stroke: .media_sheen,
            weight: .hairline,
        ),
        ui.Shape.arc(
            cx: 0.44,
            cy: 0.5,
            radius: radius,
            from: 0.822,
            to: 0.905,
            stroke: .media_sheen,
            weight: .hairline,
        ),
        ui.Shape.arc(
            cx: 0.44,
            cy: 0.5,
            radius: radius,
            from: 0.322,
            to: 0.405,
            stroke: .media_sheen,
            weight: .hairline,
        ),
    ]
}

/// A miniature gets fewer grooves so its lines stay distinct.
fn record(side: Float) -> List<ui.Shape> {
    let rings = if side < 100.0 {
        [0.235, 0.305, 0.36]
    } else if side < 220.0 {
        [0.19, 0.22, 0.26, 0.285, 0.325, 0.35, 0.38]
    } else {
        [
            0.17,
            0.19,
            0.202,
            0.214,
            0.24,
            0.252,
            0.264,
            0.276,
            0.3,
            0.312,
            0.324,
            0.348,
            0.36,
            0.372,
            0.386,
        ]
    }
    [
        ui.Shape.rect(x: 0.0, y: 0.0, w: 1.0, h: 1.0, round: 0.1, fill: .some(.track)),
        ui.Shape.ellipse(cx: 0.44, cy: 0.514, rx: 0.403, ry: 0.403, fill: .some(.track)),
        ui.Shape.ellipse(
            cx: 0.44,
            cy: 0.5,
            rx: 0.402,
            ry: 0.402,
            fill: .some(.media_ground),
            stroke: .some(.media_guide),
            weight: .hairline,
        ),
        ui.Shape.path(
            points: [0.44, 0.5, 0.112, 0.28, 0.21, 0.179],
            closed: true,
            fill: .some(.media_sheen),
            wash: true,
        ),
        ui.Shape.path(
            points: [0.44, 0.5, 0.768, 0.72, 0.67, 0.821],
            closed: true,
            fill: .some(.media_sheen),
            wash: true,
        ),
    ]
        + rings.flat_map(radius -> groove(radius))
        + [
            ui.Shape.ellipse(cx: 0.44, cy: 0.5, rx: 0.14, ry: 0.14, fill: .some(.accent)),
            ui.Shape.ellipse(
                cx: 0.44,
                cy: 0.5,
                rx: 0.119,
                ry: 0.119,
                stroke: .some(.media_guide),
                weight: .hairline,
            ),
            ui.Shape.ellipse(cx: 0.44, cy: 0.5, rx: 0.025, ry: 0.025, fill: .some(.media_ground)),
            ui.Shape.ellipse(cx: 0.44, cy: 0.496, rx: 0.014, ry: 0.014, fill: .some(.media_ink)),
        ]
}

/// The stylus follows the recording from the outside in. Rotate around
/// the bearing so the arm keeps its length when it returns to the rest.
fn pickup(playing: Bool, progress: Float, side: Float) -> List<ui.Shape> {
    let angle = if playing { 0.25 + 0.33 * progress.clamp(0.0, 1.0) } else { 0.0 }
    let x = 0.88 - 0.58 * angle.sin()
    let y = 0.15 + 0.58 * angle.cos()
    let joint_x = 0.88 - 0.51 * angle.sin()
    let joint_y = 0.15 + 0.51 * angle.cos()
    let weight = if side < 112.0 { ui.Weight.hairline } else { ui.Weight.regular }
    [
        ui.Shape.line(
            x1: 0.88,
            y1: 0.15,
            x2: x,
            y2: y,
            stroke: .media_ground,
            weight: if side < 112.0 { .regular } else { .strong },
        ),
        ui.Shape.line(x1: 0.88, y1: 0.15, x2: x, y2: y, stroke: .media_ink, weight: weight),
        ui.Shape.line(
            x1: joint_x,
            y1: joint_y,
            x2: x,
            y2: y,
            stroke: .accent,
            weight: if side < 112.0 { .regular } else { .strong },
        ),
        ui.Shape.ellipse(cx: 0.88, cy: 0.15, rx: 0.056, ry: 0.056, fill: .some(.media_ground)),
        ui.Shape.ellipse(cx: 0.88, cy: 0.15, rx: 0.037, ry: 0.037, fill: .some(.media_ink)),
        ui.Shape.ellipse(cx: 0.88, cy: 0.15, rx: 0.02, ry: 0.02, fill: .some(.media_ground)),
    ]
}

fn track_progress(p: playback.Playback) -> Float {
    if p.length > 0.0 { p.at / p.length } else { 0.0 }
}

/// Keep the same footprint for a record whose cover is unavailable.
view record_cover(cover: Text, title: Text, playing: Bool, side: Float, progress: Float = 0.0) {
    stack(min: 1dp * side, max: 1dp * side, height: 1dp * side) {
        if cover != "" {
            ui.Image(cover, alt: title, fit: .cover)
        } else {
            layers {
                ui.Drawing(
                    record(side),
                    meaning: .decoration,
                    width: .some(side),
                    height: .some(side),
                )
                ui.Drawing(
                    pickup(playing, progress, side),
                    meaning: .decoration,
                    width: .some(side),
                    height: .some(side),
                    motion: .calm,
                )
            }
        }
    }
}

/// Home keeps playback and the person's library available without a catalogue.
view home_page(lib: Library, featured: Bool, cover_side: Float) {
    let current = if let p = lib.playing { p.track } else { "" }
    let saved = lib.tracks.filter(t -> t.found_for == "" and t.id != current).take(6)
    let recs = recommendations(lib)
    let short = featured and cover_side < 200.0
    stack(gap: if short { .related } else { .section }) {
        if featured {
            if let p = lib.playing {
                stack(fill, gap: if short { .related } else { .group }, align: .center) {
                    record_cover(
                        p.cover,
                        p.title,
                        p.state == .playing,
                        side: cover_side,
                        progress: track_progress(p),
                    )
                    stack(gap: .tight, align: .center) {
                        text(p.title, role: .title)
                        if let song = lib.tracks.find(t -> t.id == p.track) {
                            text(row_line(song), role: .body, secondary: true)
                        }
                    }
                }
            }
        }
        if not saved.is_empty() {
            ui.Section(place_title("songs")) {
                for song in saved {
                    ui.ListRow(
                        title: song.title,
                        secondary: row_line(song),
                        icon: .music,
                        meta: if song.seconds > 0 { clock(song.seconds) },
                    ) {
                        on activate: play_song(song)
                    }
                }
            }
        }
        if current == "" and saved.is_empty() and lib.suggestions.is_empty() and recs.is_empty() {
            ui.EmptyState(
                "Find music",
                message: "Search the catalogue, or open an audio file from this device.",
                icon: .music,
                action: "Open audio file",
            ) {
                on act: file.choose(open_audio_file(lib), accept: audio_kinds())
            }
            row(align: .center, distribute: .center) {
                ui.Button("Refresh", icon: .refresh) {
                    on press: refresh(lib)
                }
            }
        } else {
            row(
                gap: .tight,
                wrap: true,
                align: .center,
                distribute: if featured or space.compact { .center } else { .start },
            ) {
                ui.Button("Open audio file", icon: .file_plus, role: .plain) {
                    on press: file.choose(open_audio_file(lib), accept: audio_kinds())
                }
                ui.Button("Refresh", icon: .refresh, icon_only: true, role: .plain) {
                    on press: refresh(lib)
                }
            }
            // What the library itself suggests, before the catalogue's own rows: each song names
            // the choice of the person's that brought it here.
            if not recs.is_empty() {
                ui.Section("Made from your library") {
                    stack(gap: .tight) {
                        for t in recs {
                            row(gap: .tight, align: .center) {
                                ui.ListRow(
                                    title: t.title,
                                    secondary: rec_reason(lib, t),
                                    icon: .music,
                                    item: t,
                                ) {
                                    on activate: play_rec(t)
                                }
                                ui.Button("Play", icon: .play, icon_only: true) {
                                    on press: play_rec(t)
                                }
                                ui.Button("Hide", icon: .eye_off, icon_only: true) {
                                    on press: hide_rec(lib, t)
                                }
                            }
                        }
                    }
                }
            }
            for section in lib.sections.sort_by(.order, asc) {
                ui.Section(section.title) {
                    ui.MediaGrid(size: .small) {
                        for row in lib.suggestions.filter(s -> s.section == section.title) {
                            ui.MediaCard(
                                row,
                                title: row.title,
                                picture: row.cover,
                                meta: [row.subtitle],
                            ) {
                                on activate: open_suggestion(lib, row)
                            }
                        }
                    }
                }
            }
        }
        // What Spotify keeps that this page does not show yet: one more page of each, where
        // Spotify said there is one.
        if lib.catalogue == "spotify" and lib.spotify_state == "connected" {
            row(gap: .tight, wrap: true) {
                if lib.spotify_next_tracks > 0 {
                    ui.Button("More liked songs", icon: .chevron_down) {
                        on press: spotify_more(lib, "tracks")
                    }
                }
                if lib.spotify_next_albums > 0 {
                    ui.Button("More saved albums", icon: .chevron_down) {
                        on press: spotify_more(lib, "albums")
                    }
                }
                if lib.spotify_next_playlists > 0 {
                    ui.Button("More playlists", icon: .chevron_down) {
                        on press: spotify_more(lib, "playlists")
                    }
                }
                if lib.spotify_next_artists > 0 {
                    ui.Button("More followed artists", icon: .chevron_down) {
                        on press: spotify_more(lib, "artists")
                    }
                }
            }
        }
    }
}

/// The search page: what the catalogue found for the words typed. The field asks for a query;
/// a search that the system's own search or an agent ran shows its results here too.
view search_page(lib: Library) {
    state typed: Text = ""
    stack(gap: .related) {
        ui.TextInput(bind: typed, placeholder: "Search YouTube Music", autofocus: true, fill) {
            on submit: search(lib, typed)
        }
        if lib.search_state == "" {
            ui.EmptyState(
                "Search the catalogue",
                message: "Type a song, album, or artist above to search the catalogue.",
                icon: .search,
            )
        } else if lib.search_state == "searching" {
            ui.EmptyState("Searching…")
        } else if lib.search_trouble != "" {
            ui.EmptyState("The catalogue did not answer", message: lib.search_trouble, icon: .info)
        } else {
            track_list(lib, lib.tracks.filter(t -> t.found_for != ""), "")
            let albums = lib.albums.filter(a -> a.found_for != "")
            let artists = lib.artists.filter(a -> a.found_for != "")
            let playlists = lib.playlists.filter(p -> p.found_for != "")
            if not albums.is_empty() {
                ui.Section("Albums") {
                    album_grid(lib, albums)
                }
            }
            if not artists.is_empty() {
                ui.Section("Artists") {
                    artist_grid(lib, artists)
                }
            }
            if not playlists.is_empty() {
                ui.Section("Catalogue playlists") {
                    ui.MediaGrid(size: .small) {
                        for p in playlists {
                            ui.MediaCard(p, title: p.title, picture: p.cover, meta: [p.subtitle]) {
                                on activate: open(p)
                            }
                        }
                    }
                }
            }
        }
    }
}

/// The songs as rows a person plays: a row plays the songs from where it stands, and the row's
/// mark says what the person did with the song.
view track_list(lib: Library, songs: List<Track>, empty: Text) {
    if songs.is_empty() {
        ui.EmptyState(empty)
    } else {
        ui.VirtualList(selection_follows_focus: true, in_column: false) {
            on activate(x: Track): play_song(x)
            for song in songs {
                let seconds = track_seconds(lib, song)
                ui.ListItem(item: song) {
                    // Picked up, a song travels as itself: a playlist's row takes it, here or
                    // beside this window. The shared drag carries the resource, not a private
                    // gesture.
                    ui.DragSource("tl:so.tilo.music:{song.id}", title: song.title) {
                        ui.ListRow(
                            title: song.title,
                            secondary: row_line(song),
                            meta: if seconds > 0 { clock(seconds) },
                            mark: if song.liked { .heart },
                            icon: if now_playing(lib) == song.id { .speaker } else { .music },
                        )
                    }
                }
            }
        }
    }
}

/// Prefer the measured duration only for the song loaded in the player.
fn track_seconds(lib: Library, song: Track) -> Int {
    if let p = lib.playing {
        if p.track == song.id and p.length >= 1.0 { p.length.to_int() } else { song.seconds }
    } else { song.seconds }
}

/// A row's line: who sings the song, then its album when they are known.
fn row_line(song: Track) -> Text {
    if song.artist == "" {
        song.album
    } else if song.album != "" { "{song.artist}, {song.album}" } else { song.artist }
}

/// The albums as cards.
view album_grid(lib: Library, albums: List<Album>) {
    if albums.is_empty() {
        ui.EmptyState("No albums yet")
    } else {
        ui.MediaGrid(size: .regular) {
            for a in albums {
                ui.MediaCard(a, title: a.title, picture: a.cover, meta: [a.artist]) {
                    on activate: open(a)
                }
            }
        }
    }
}

/// The artists as cards.
view artist_grid(lib: Library, artists: List<Artist>) {
    if artists.is_empty() {
        ui.EmptyState("No artists yet")
    } else {
        ui.MediaGrid(size: .small) {
            for a in artists {
                ui.MediaCard(a, title: a.name, picture: a.avatar) {
                    on activate: open(a)
                }
            }
        }
    }
}

/// Catalogue playlists fetched from the active streaming source.
view catalogue_playlists(lib: Library) {
    stack(gap: .related) {
        if lib.playlists.is_empty() {
            ui.EmptyState(
                "No catalogue playlists yet",
                message: "Refresh or search your music source to load playlists.",
                icon: .list,
            )
        } else {
            ui.MediaGrid {
                for pl in lib.playlists.sort_by(.title, asc) {
                    ui.MediaCard(
                        pl,
                        title: pl.title,
                        picture: pl.cover,
                        meta: [pl.subtitle, count_text(pl.track_count)],
                    ) {
                        on activate: open(pl)
                    }
                }
            }
        }
    }
}

/// Full Now Playing view with large album art, metadata, audio speed/EQ controls, and synced/unsynced lyrics.
view now_playing_page(lib: Library) {
    stack(gap: .group) {
        if let p = lib.playing {
            if p.track == "" {
                ui.EmptyState(
                    "Nothing playing",
                    message: "Pick a song from your library or search to start listening.",
                    icon: .disc_3,
                )
            } else {
                let song = lib.tracks.find(t -> t.id == p.track)
                let paired = space.width >= 50.0
                row(gap: .section, align: .start) {
                    stack(fill, gap: if space.compact { .related } else { .group }) {
                        let narrow = space.width < 24.0
                        if narrow {
                            row(distribute: .center) {
                                record_cover(
                                    p.cover,
                                    p.title,
                                    p.state == .playing,
                                    side: 96.0,
                                    progress: track_progress(p),
                                )
                            }
                        }
                        row(gap: .sibling, align: .center) {
                            if not narrow {
                                let side = if space.compact { 64.0 } else { 160.0 }
                                record_cover(
                                    p.cover,
                                    p.title,
                                    p.state == .playing,
                                    side: side,
                                    progress: track_progress(p),
                                )
                            }
                            stack(gap: .tight, align: if narrow { .center } else { .start }, fill) {
                                text(p.title, role: .title)
                                if p.artist != "" {
                                    text(p.artist, role: .body, secondary: true)
                                }
                            }
                        }
                        ui.Facts {
                            if let s = song {
                                if s.album != "" {
                                    ui.Fact(s.album, icon: .disc_3)
                                }
                                if s.offline != "" {
                                    ui.Fact("Kept offline", icon: .download)
                                }
                            }
                            if p.source.starts_with("spotify:") {
                                ui.Fact("Spotify", icon: .radio)
                            }
                        }
                        if let s = song {
                            row(gap: .related, align: .center, wrap: true) {
                                ui.Button(
                                    if s.liked { "Liked" } else { "Like" },
                                    icon: .heart,
                                    toggled: s.liked,
                                ) {
                                    on press: like(s)
                                }
                                if s.offline == "" {
                                    ui.Button("Keep offline", icon: .download) {
                                        on press: keep_offline(s)
                                    }
                                }
                                if not lib.mixtapes.is_empty() {
                                    ui.MenuButton("Add to mixtape", icon: .list_music) {
                                        for m in lib.mixtapes {
                                            ui.MenuItem(m.name) {
                                                on choose: mixtape_add(m, s)
                                            }
                                        }
                                    }
                                }
                                if s.lyrics != "" {
                                    ui.Button("Refresh lyrics", icon: .quote, role: .plain) {
                                        on press: find_lyrics(s)
                                    }
                                }
                            }
                        }
                        audio_controls_section(lib)
                    }
                    if paired {
                        stack(fill) {
                            lyrics_panel(lib, p)
                        }
                    }
                }
                if not paired {
                    lyrics_panel(lib, p)
                }
            }
        } else {
            ui.EmptyState(
                "Nothing playing",
                message: "Pick a song from your library or search to start listening.",
                icon: .disc_3,
            )
        }
    }
}

/// Audio playback speed and equalizer preset controls.
view audio_controls_section(lib: Library) {
    ui.Section("Audio controls") {
        row(gap: .group, align: .start, wrap: true) {
            stack(gap: .tight, align: .start) {
                text("Speed", role: .caption, secondary: true)
                ui.MenuButton("{lib.playback_rate}×", icon: .gauge) {
                    ui.MenuItem("0.75×", checked: lib.playback_rate == 0.75) {
                        on choose: set_playback_rate(lib, 0.75)
                    }
                    ui.MenuItem("1×", checked: lib.playback_rate == 1.0) {
                        on choose: set_playback_rate(lib, 1.0)
                    }
                    ui.MenuItem("1.25×", checked: lib.playback_rate == 1.25) {
                        on choose: set_playback_rate(lib, 1.25)
                    }
                    ui.MenuItem("1.5×", checked: lib.playback_rate == 1.5) {
                        on choose: set_playback_rate(lib, 1.5)
                    }
                    ui.MenuItem("2×", checked: lib.playback_rate == 2.0) {
                        on choose: set_playback_rate(lib, 2.0)
                    }
                }
            }
            stack(gap: .tight, align: .start) {
                text("Equalizer", role: .caption, secondary: true)
                ui.MenuButton(eq_label(lib.eq_preset), icon: .sliders_horizontal) {
                    ui.MenuItem("Flat", checked: lib.eq_preset == "flat") {
                        on choose: set_eq_preset(lib, "flat")
                    }
                    ui.MenuItem("Bass boost", checked: lib.eq_preset == "bass_boost") {
                        on choose: set_eq_preset(lib, "bass_boost")
                    }
                    ui.MenuItem("Vocal", checked: lib.eq_preset == "vocal") {
                        on choose: set_eq_preset(lib, "vocal")
                    }
                    ui.MenuItem("Acoustic", checked: lib.eq_preset == "acoustic") {
                        on choose: set_eq_preset(lib, "acoustic")
                    }
                    ui.MenuItem("Electronic", checked: lib.eq_preset == "electronic") {
                        on choose: set_eq_preset(lib, "electronic")
                    }
                    ui.MenuItem("Late night", checked: lib.eq_preset == "late_night") {
                        on choose: set_eq_preset(lib, "late_night")
                    }
                }
            }
        }
    }
}

/// Synced LRC or unsynced lyrics panel for the active playback session.
view lyrics_panel(lib: Library, p: playback.Playback) {
    ui.Section("Lyrics") {
        if let song = lib.tracks.find(t -> t.id == p.track) {
            if song.lyrics != "" {
                if has_lrc_lines(song.lyrics) {
                    let lines = song.lyrics.split("\n").filter(l -> l.trim() != "")
                    let active_sec = active_lrc_second(lines, p.at)
                    stack(gap: .tight) {
                        for line in lines {
                            let sec = lrc_seconds(line)
                            let words = lrc_words(line)
                            if words != "" {
                                ui.ListRow(
                                    title: words,
                                    secondary: if sec >= 0.0 { clock(sec.to_int()) } else { "" },
                                    selected: sec >= 0.0 and sec == active_sec,
                                    icon: if sec >= 0.0 and sec == active_sec {
                                        .volume_2
                                    } else { .quote },
                                ) {
                                    on activate: if sec >= 0.0 and p.length > 0.0 {
                                        playback.seek(p, place: (sec / p.length).clamp(0.0, 1.0))
                                    } else { playback.toggle(p) }
                                }
                            }
                        }
                    }
                } else {
                    text(song.lyrics, role: .reading)
                }
            } else {
                ui.EmptyState(
                    "No lyrics yet",
                    message: "Ask the catalogue for the words of what plays.",
                    icon: .quote,
                    action: "Find lyrics",
                    inline: true,
                ) {
                    on act: lyrics_of(lib, p)
                }
            }
        } else {
            text("No track selected.", role: .caption, secondary: true)
        }
    }
}

/// Queue & listening history page inside the library shell.
view queue_page(lib: Library) {
    stack(gap: .group) {
        if let p = lib.playing {
            let songs = p.queue.flat_map(item -> lib.tracks.filter(t -> t.id == item.ref))
            row(gap: .related, align: .center, wrap: true) {
                text("Up next", role: .title)
                spacer()
                ui.Button("Shuffle", icon: .shuffle, toggled: p.shuffle, size: .small) {
                    on press: playback.shuffle_toggle(p)
                }
                ui.Button(
                    "Repeat: {repeat_label(p.repeat)}",
                    icon: .repeat,
                    toggled: p.repeat != "off",
                    size: .small,
                ) {
                    on press: playback.cycle_repeat(p)
                }
                ui.Button("Clear queue", icon: .trash, size: .small) {
                    on press: clear_queue(p)
                }
            }
            if songs.is_empty() {
                ui.EmptyState("Nothing queued", icon: .list_music, inline: true)
            } else {
                ui.VirtualList(selection_follows_focus: true, in_column: true) {
                    on reorder(ids: List<Text>): queue_moved(p, ids)
                    on activate(x: Track): play_queued(lib, x)
                    for song in songs {
                        ui.ListItem(item: song) {
                            row(gap: .tight, align: .center) {
                                ui.ListRow(
                                    title: song.title,
                                    secondary: song.artist,
                                    icon: if p.track == song.id { .speaker } else { .music },
                                )
                                let q_idx = if let qi = p.queue.find(i -> i.ref == song.id) {
                                    p.queue.index_of(qi) ?? 0
                                } else { 0 }
                                ui.Button(
                                    "Move up in the queue",
                                    icon: .arrow_up,
                                    icon_only: true,
                                    role: .plain,
                                    enabled: q_idx > 0,
                                    description: "This item is already first in the queue",
                                ) {
                                    on press: playback.queue_up(p, q_idx)
                                }
                                ui.Button(
                                    "Move down in the queue",
                                    icon: .arrow_down,
                                    icon_only: true,
                                    role: .plain,
                                    enabled: q_idx < p.queue.len() - 1,
                                    description: "This item is already last in the queue",
                                ) {
                                    on press: playback.queue_down(p, q_idx)
                                }
                                ui.Button(
                                    "Remove from queue",
                                    icon: .x,
                                    icon_only: true,
                                    role: .plain,
                                ) {
                                    on press: playback.queue_remove(p, q_idx)
                                }
                            }
                        }
                    }
                }
            }
        } else {
            ui.EmptyState("Nothing queued", icon: .list_music, inline: true)
        }
        ui.Section("Listening history") {
            if lib.history.is_empty() {
                text("No songs played yet.", role: .caption, secondary: true)
            } else {
                stack(gap: .tight) {
                    row(gap: .related, align: .center) {
                        spacer()
                        ui.Button("Clear history", icon: .trash, size: .small) {
                            on press: clear_history(lib)
                        }
                    }
                    for entry in lib.history.sort_by(.played_at, desc).take(25) {
                        ui.ListRow(title: entry.title, secondary: entry.artist, icon: .history) {
                            on activate: play_from_history(lib, entry)
                        }
                    }
                }
            }
        }
    }
}

/// The person's playlists, made from the library.
view mixtape_list(lib: Library) {
    state name: Text = ""
    stack(gap: .related) {
        row(gap: .tight, align: .center) {
            ui.TextInput(bind: name, placeholder: "Playlist name", fill) {
                on submit: new_mixtape(lib, name).then(set(name, ""))
            }
            ui.Button("New playlist", icon: .plus) {
                on press: new_mixtape(lib, name).then(set(name, ""))
            }
        }
        if lib.mixtapes.is_empty() {
            ui.EmptyState("No playlists of your own yet", icon: .list_music, inline: true)
        } else {
            ui.Section(title: "Your playlists") {
                for m in lib.mixtapes.sort_by(.name, asc) {
                    ui.DropTarget {
                        on drop(song: Track): mixtape_add_dropped(m, song)
                        ui.ListRow(
                            title: m.name,
                            secondary: m.description,
                            icon: .list_music,
                            meta: count_text(m.tracks.len()),
                            wrap_title: true,
                            disclosure: true,
                        ) {
                            on activate: open(m)
                        }
                    }
                }
            }
        }
    }
}

/// What the recommendations may draw on, and the artists the person ruled out.
view taste_page(lib: Library) {
    let taste = lib.taste
    stack(gap: .group) {
        ui.Section("What suggestions may draw on") {
            ui.Button("Artists followed", toggled: taste.followed_artists) {
                on press: update_taste(lib, "followed_artists", not taste.followed_artists)
            }
            ui.Button("Songs liked", toggled: taste.liked_songs) {
                on press: update_taste(lib, "liked_songs", not taste.liked_songs)
            }
            ui.Button("Albums kept", toggled: taste.saved_albums) {
                on press: update_taste(lib, "saved_albums", not taste.saved_albums)
            }
            ui.Button("Artists like these", toggled: taste.similar_artists) {
                on press: update_taste(lib, "similar_artists", not taste.similar_artists)
            }
            ui.Text(
                "Suggestions come from these choices alone: no listening history, and nothing asked of a catalogue.",
                role: .caption,
                secondary: true,
            )
        }
        let preferred = lib.artists.filter(a -> taste.preferred.contains(a.key))
        let hidden = lib.tracks.filter(t -> taste.hidden.contains(t.id))
        if not preferred.is_empty() {
            ui.Section("More of these artists") {
                for a in preferred {
                    row(gap: .tight, align: .center) {
                        ui.ListRow(title: a.name, icon: .users, item: a)
                        ui.Button("Stop preferring", icon: .x, icon_only: true) {
                            on press: prefer_artist(lib, a)
                        }
                    }
                }
            }
        }
        if not hidden.is_empty() {
            ui.Section("Hidden songs") {
                for t in hidden {
                    row(gap: .tight, align: .center) {
                        ui.ListRow(title: t.title, secondary: t.artist, icon: .music, item: t)
                        ui.Button("Suggest this again", icon: .eye, icon_only: true) {
                            on press: restore_rec(lib, t)
                        }
                    }
                }
            }
        }
        ui.Section("Catalogue") {
            ui.Button("YouTube Music", toggled: lib.catalogue == "youtube") {
                on press: set_catalogue(lib, "youtube")
            }
            ui.Button("Spotify", toggled: lib.catalogue == "spotify") {
                on press: set_catalogue(lib, "spotify")
            }
            ui.Button("Off") {
                on press: set_catalogue(lib, "off")
            }
        }
        ui.Section("Spotify") {
            if lib.spotify_state == "connecting" {
                ui.Link(lib.connect_url, label: "Sign in on Spotify")
                ui.Button("I signed in", icon: .check) {
                    on press: finish_spotify(lib)
                }
            } else if lib.spotify_state == "connected" {
                text(spotify_account_line(lib), role: .caption, secondary: true)
                if lib.spotify_now != "" {
                    text(lib.spotify_now, role: .subheading)
                }
                row(gap: .tight, align: .center, wrap: true) {
                    ui.Button("Previous", icon: .skip_back) {
                        on press: remote_previous(lib)
                    }
                    ui.Button(
                        if lib.spotify_playing { "Pause" } else { "Play" },
                        icon: if lib.spotify_playing { .pause } else { .play },
                    ) {
                        on press: if lib.spotify_playing {
                            remote_pause(lib)
                        } else { remote_play(lib) }
                    }
                    ui.Button("Next", icon: .skip_forward) {
                        on press: remote_next(lib)
                    }
                    ui.Button("Refresh", icon: .refresh) {
                        on press: spotify_devices(lib)
                    }
                    ui.Button("Disconnect", icon: .x) {
                        on press: disconnect_spotify(lib)
                    }
                }
                for d in lib.devices {
                    ui.ListRow(
                        title: d.name,
                        secondary: device_line(d),
                        icon: if d.active { .speaker } else { .monitor },
                    ) {
                        trailing: {
                            ui.Button(
                                if d.active { "Playing here" } else { "Play here" },
                                toggled: d.active,
                            ) {
                                on press: transfer_playback(lib, d)
                            }
                        }
                    }
                }
            } else if lib.spotify_state == "expired" {
                text(
                    "Spotify ended the sign-in. Connect again to keep using what you keep there.",
                    role: .caption,
                    secondary: true,
                )
                ui.Button("Reconnect Spotify", icon: .link) {
                    on press: connect_spotify(lib)
                }
            } else if lib.spotify_state == "trouble" {
                text(lib.spotify_trouble, role: .caption, secondary: true)
                ui.Button("Connect Spotify", icon: .link) {
                    on press: connect_spotify(lib)
                }
            } else {
                ui.Button("Connect Spotify", icon: .link) {
                    on press: connect_spotify(lib)
                }
            }
        }
        if lib.spotify_state == "connected" {
            ui.Section("What plays next there") {
                ui.Button("Read Spotify's queue", icon: .refresh) {
                    on press: spotify_queue(lib)
                }
                if lib.spotify_queue.is_empty() {
                    text("Spotify's queue has not been read yet.", role: .caption, secondary: true)
                } else {
                    for q in lib.spotify_queue {
                        row(gap: .tight, align: .center) {
                            ui.ListRow(title: q.title, secondary: queue_line(q), icon: .music)
                            ui.Button("Play", icon: .play, icon_only: true) {
                                on press: remote_play(lib, q.key)
                            }
                        }
                    }
                }
            }
        }
    }
}

/// The kinds of file that open the music player. The compiler writes them into the app's
/// manifest, so Files and the person's own file system offer the app for exactly these.
fn audio_kinds() -> List<Text> {
    [
        "audio/wav",
        "audio/x-wav",
        "audio/wave",
        "audio/mpeg",
        "audio/flac",
        "audio/x-flac",
        "audio/ogg",
        "audio/opus",
        "audio/mp4",
        "audio/aac",
        "audio/aiff",
        "audio/x-aiff",
    ]
}

/// Opens an audio file: the file a person picked, or one Files handed over, and plays it. The
/// song it already made opens instead of a second copy, so its place in history stays one.
primary action open_audio_file(lib: Library, file: File) -> Track uses time (
    icon: .file_plus,
    did: "added a song",
    key: "Ctrl+O",
    opens: [
    "audio/wav",
    "audio/x-wav",
    "audio/wave",
    "audio/mpeg",
    "audio/flac",
    "audio/x-flac",
    "audio/ogg",
    "audio/opus",
    "audio/mp4",
    "audio/aac",
    "audio/aiff",
    "audio/x-aiff",
    .wav,
    .mp3,
    .flac,
    .ogg,
    .oga,
    .opus,
    .m4a,
    .aac,
    .aif,
    .aiff,
],
) {
    let song = if let existing = lib.tracks.find(t -> t.stream == file.url) {
        existing
    } else {
        lib.tracks.insert(Track(title: stem(file.name), stream: file.url))
    }
    play_in_session(song)
    song
}

/// Where a song's bytes play from: where the device keeps them, else the catalogue's stream.
fn song_source(t: Track) -> Text {
    if t.offline != "" { t.offline } else { t.stream }
}

/// The source the session plays, as the song it plays reads now: the catalogue writes a fresh
/// address when its stream was cut short or its old one expired, and the band opens that one at
/// the place it stands.
fn playing_source(lib: Library, p: playback.Playback) -> Text {
    if let song = lib.tracks.find(t -> t.id == p.track) { song_source(song) } else { p.source }
}

/// Keeps the session's source the song's own address, so the live card and another device play
/// the one the catalogue last answered with.
action follow_stream(lib: Library, p: playback.Playback) {
    let source = playing_source(lib, p)
    if source != "" and source != p.source { playback.set_source(p, source) }
}

/// The item a song queues as: its reference, what it is called and who sings it, its cover,
/// where its bytes play from, and how long it is.
fn item_of(t: Track) -> playback.Item {
    playback.Item(
        ref: t.id,
        title: t.title,
        artist: t.artist,
        cover: t.cover,
        source: song_source(t),
        length: t.seconds.to_float(),
    )
}

/// Plays a song in the shared player and keeps it in listening history.
action play_in_session(t: Track) uses time (icon: .play) {
    require not t.stream.starts_with("spotify:") "Play this song on Spotify"
    let lib = root Library
    lib.player_trouble = ""
    record_history(lib, t)
    playback.play_list(session(lib), [item_of(t)], at: 0)
}

/// Plays one song, alone: what a row's press does. The place is the shared session's own
/// record, so the song continues on this device or another.
action play_song(t: Track) uses time (icon: .play) {
    if t.stream.starts_with("spotify:") {
        let lib = root Library
        lib.player_trouble = ""
        record_history(lib, t)
        outside("music.spotify", ["play", t.stream])
    } else { play_in_session(t) }
}

/// Sets the playback rate multiplier (0.5× to 2.0×).
action set_playback_rate(lib: Library, rate: Float) (icon: .gauge, did: "changed playback speed") {
    lib.playback_rate = rate.clamp(0.5, 2.0)
}

/// Sets the equalizer preset (`flat`, `bass_boost`, `vocal`, `acoustic`, `electronic`, `late_night`).
action set_eq_preset(lib: Library, preset: Text) (
    icon: .sliders_horizontal,
    did: "changed equalizer preset",
) {
    require preset == "flat"
        or preset == "bass_boost"
        or preset == "vocal"
        or preset == "acoustic"
        or preset == "electronic"
        or preset == "late_night" "Unknown equalizer preset"
    lib.eq_preset = preset
}

/// Clears every song from the playback queue.
action clear_queue(p: playback.Playback) (
    icon: .trash,
    label: "Clear queue",
    did: "cleared the queue",
) {
    require not p.queue.is_empty() "The queue is already empty"
    for item in p.queue.map(i -> i) {
        playback.queue_remove(p, 0)
    }
}

/// Records `t` in the library's listening history.
action record_history(lib: Library, t: Track) uses time {
    if let existing = lib.history.find(h -> h.track_id == t.id) {
        existing.played_at = now
        return
    }
    lib.history.insert(
        PlayHistoryEntry(
            track_id: t.id,
            title: t.title,
            artist: t.artist,
            cover: t.cover,
            played_at: now,
        ),
    )
}

/// Clears all listening history entries.
destructive action clear_history(lib: Library) (
    icon: .trash,
    label: "Clear history",
    did: "cleared listening history",
) {
    let held = lib.history.map(h -> h)
    for h in held {
        lib.history.remove(h)
    }
}

/// Plays a track from the listening history.
action play_from_history(lib: Library, entry: PlayHistoryEntry) uses time (icon: .play) {
    if let song = lib.tracks.find(t -> t.id == entry.track_id) { play_song(song) }
}

/// Plays an album's songs from the top.
action play_album(a: Album) (icon: .play) {
    let lib = root Library
    lib.player_trouble = ""
    let songs = lib.tracks.filter(t -> t.album_key == a.key)
    playback.play_list(session(lib), songs.map(t -> item_of(t)), at: 0)
}

/// Plays a mixtape's songs in the person's order.
action play_mixtape(m: Mixtape) (icon: .play, label: "Play playlist") {
    let lib = root Library
    lib.player_trouble = ""
    playback.play_list(session(lib), m.tracks.map(item -> item), at: 0)
}

/// Playing a row continues through this playlist in its saved order.
action play_mixtape_item(m: Mixtape, item: playback.Item) {
    let lib = root Library
    if let at = m.tracks.index_of(item) {
        if item.source.starts_with("spotify:") {
            if let song = lib.tracks.find(t -> t.id == item.ref) { play_song(song) }
        } else {
            lib.player_trouble = ""
            playback.play_list(session(lib), m.tracks.map(i -> i), at: at)
        }
    }
}

/// A removed library song can still be taken out of the saved playlist.
action remove_mixtape_item(m: Mixtape, item: playback.Item) {
    let lib = root Library
    if let song = lib.tracks.find(t -> t.id == item.ref) {
        mixtape_remove(m, song)
    } else if m.tracks.contains(item) { m.tracks.remove(item) }
}

/// The rest of `link` past `prefix`, or empty text when it does not start with it.
fn link_after(link: Text, prefix: Text) -> Text {
    if link.starts_with(prefix) { link.slice(prefix.len(), link.len()) } else { "" }
}

/// Opens a `music://` link: the song it names plays, and the album, artist or playlist it names
/// opens on its page. A shell hands a link here whether or not a window of Music is open, and what
/// this returns opens in the window; a link this library holds nothing for shows the library.
action open_link(lib: Library, link: Text) -> host.Resource {
    let track = link_after(link, "music://track/")
    if track != "" {
        if let t = lib.tracks.find(x -> x.key == track) {
            play_song(t)
            return t
        }
    }
    let album = link_after(link, "music://album/")
    if album != "" {
        if let a = lib.albums.find(x -> x.key == album) {
            return a
        }
    }
    let artist = link_after(link, "music://artist/")
    if artist != "" {
        if let a = lib.artists.find(x -> x.key == artist) {
            return a
        }
    }
    let playlist = link_after(link, "music://playlist/")
    if playlist != "" {
        if let p = lib.playlists.find(x -> x.key == playlist) {
            return p
        }
    }
    lib
}

/// The queue of what plays: the songs it holds, in order. A row dropped in another place moves
/// its item there, and the session's own action keeps the order.
view queue(p: playback.Playback) {
    let lib = root Library
    std.page(p) {
        queue_page(lib)
    }
}

/// The words of what plays: the song's own lyrics, album art, audio controls, or what it takes to ask for them.
view lyrics(p: playback.Playback) {
    let lib = root Library
    std.page(p) {
        now_playing_page(lib)
    }
}

/// Plays a song from its place in the queue, keeping the rest of the queue as it stands.
action play_queued(lib: Library, t: Track) (icon: .play, label: "Play queued song") {
    let p = session(lib)
    if let at = p.queue.index_of(item_of(t)) { playback.select(p, at) }
}

/// Adds a song to what follows.
action add_to_queue(lib: Library, t: Track) (icon: .list) {
    let p = session(lib)
    playback.queue_add(p, item_of(t))
}

/// Queues a song right after what plays.
action play_next(lib: Library, t: Track) (icon: .forward, label: "Play next") {
    let p = session(lib)
    playback.queue_play_next(p, item_of(t))
}

/// Asks for the words of what plays, keeping the session it asks for.
action lyrics_now(lib: Library) (icon: .quote) {
    let p = session(lib)
    lyrics_of(lib, p)
}

/// Why the library suggests `t`, in the person's own words, or empty where nothing they chose
/// connects the song to the library.
fn rec_reason(lib: Library, t: Track) -> Text {
    let taste = lib.taste
    if t.liked
        or t.stream == ""
        or taste.hidden.contains(t.id)
        or taste.dismissed.contains(t.artist_key) {
        return ""
    }
    if t.artist_key == "" {
        return ""
    }
    if taste.followed_artists and lib.artists.any(a -> a.key == t.artist_key and a.followed) {
        return "Because you follow {t.artist}."
    }
    if taste.saved_albums
        and t.album_key != ""
        and lib.albums.any(a -> a.key == t.album_key and a.in_library) {
        return "From an album you kept."
    }
    if taste.liked_songs {
        if let seed = lib.tracks.find(
                x -> x.liked and x.artist_key == t.artist_key and x.id() != t.id(),
            ) {
            return "Because you liked {seed.title}."
        }
    }
    if taste.similar_artists {
        let kind = taste_genre(lib, t.artist_key)
        if kind != "" {
            return "Because you listen to {kind}."
        }
    }
    ""
}

/// The artists in the library who play a kind of music `a` plays: what the catalogue's genres
/// say is like them.
fn similar_artists(lib: Library, a: Artist) -> List<Artist> {
    lib.artists.filter(x -> x.key != a.key and shared_genre(a, x) != "")
}

/// A kind of music both artists play, as the catalogue lists them; empty when they share none.
fn shared_genre(a: Artist, b: Artist) -> Text {
    a.genres.find(g -> b.genres.contains(g)) ?? ""
}

/// Whether the person listens to `a`: they follow them, like a song of theirs, or keep one of
/// their albums, if that is a choice their taste still draws on.
fn listened(lib: Library, a: Artist) -> Bool {
    let taste = lib.taste
    if taste.followed_artists and a.followed {
        return true
    }
    if taste.liked_songs and lib.tracks.any(t -> t.liked and t.artist_key == a.key) {
        return true
    }
    taste.saved_albums and lib.albums.any(x -> x.in_library and x.artist_key == a.key)
}

/// A kind of music the person already listens to that the artist `song_by` plays, as the
/// catalogue names it: how a song by an artist they have not heard is still a suggestion.
fn taste_genre(lib: Library, song_by: Text) -> Text {
    if song_by == "" {
        return ""
    }
    if let artist = lib.artists.find(x -> x.key == song_by) {
        for a in lib.artists {
            if a.key != song_by and listened(lib, a) {
                let shared = shared_genre(artist, a)
                if shared != "" {
                    return shared
                }
            }
        }
    }
    ""
}

/// The songs the library suggests: what the person's likes, kept albums and followed artists
/// connect to, the artists they asked more of first, at most eight. Every one names the choice
/// that brought it, as [`rec_reason`] says it.
fn recommendations(lib: Library) -> List<Track> {
    let connected = lib.tracks.filter(t -> rec_reason(lib, t) != "")
    let preferred = connected.filter(t -> lib.taste.preferred.contains(t.artist_key))
    let rest = connected.filter(t -> not lib.taste.preferred.contains(t.artist_key))
    [preferred, rest].flat_map(x -> x).take(8)
}

/// Plays a suggested song.
action play_rec(t: Track) (icon: .play) {
    play_song(t)
}

/// Hides a song from the suggestions. History can undo it, and the taste page brings it back.
action hide_rec(lib: Library, t: Track) (icon: .eye_off, label: "Hide this suggestion") {
    lib.taste.hidden.add(t.id)
}

/// Brings a hidden song back into the suggestions.
action restore_rec(lib: Library, t: Track) (icon: .eye, label: "Suggest this again") {
    lib.taste.hidden.remove(t.id)
}

/// The chosen cover or up to four distinct sleeves in playlist order.
fn mixtape_covers(m: Mixtape) -> List<Text> {
    if m.cover != "" {
        return [m.cover]
    }
    let covers: List<Text> = []
    for item in m.tracks {
        if item.cover != "" and not covers.contains(item.cover) {
            covers = covers + [item.cover]
            if covers.len() == 4 {
                return covers
            }
        }
    }
    covers
}

/// The song that plays, while it plays, so a row marks it.
fn now_playing(lib: Library) -> Text {
    if let p = lib.playing {
        if p.state == .playing { p.track } else { "" }
    } else { "" }
}

/// Moves the dragged row where it was dropped: the two ids its reorder carries.
action queue_moved(p: playback.Playback, ids: List<Text>) {
    if ids.len() < 2 {
        return
    }
    playback.queue_move(p, ids.at(0) ?? "", ids.at(1) ?? "")
}

/// Likes a song, or takes the like back. Where the song is Spotify's and the person's Spotify
/// is connected, their Spotify library keeps it too, and what Spotify says is what the song
/// shows.
action like(t: Track, liked: Bool = not t.liked) (icon: .heart) {
    t.liked = liked
    let lib = root Library
    if lib.catalogue == "spotify"
        and lib.spotify_state == "connected"
        and t.key.starts_with("spotify:") {
        outside("music.spotify", ["like", t.key, told(liked)])
    }
}

/// Likes what plays.
action like_playing(p: playback.Playback, liked: Bool = true) (icon: .heart) {
    let lib = root Library
    if let song = lib.tracks.find(t -> t.id == p.track) { like(song, liked) }
}

/// Keeps a song on this device, for playing with no network.
action keep_offline(t: Track) (icon: .download) {
    if t.offline != "" {
        return
    }
    if t.stream == "" {
        outside("music.stream", t.key)
        return
    }
    outside("music.pin", [t.stream, t.title])
}

/// Takes the kept copy away; the song still plays from the catalogue.
action remove_offline(t: Track) (icon: .trash, label: "Remove download") {
    t.offline = ""
}

/// Keeps an album in the library, or takes it out: at Spotify too, when it is a Spotify album
/// and the person's Spotify is connected.
action save_album(a: Album, keep: Bool = not a.in_library) (icon: .bookmark) {
    a.in_library = keep
    let lib = root Library
    if lib.catalogue == "spotify"
        and lib.spotify_state == "connected"
        and a.key.starts_with("spotify:") {
        outside("music.spotify", ["save_album", a.key, told(keep)])
    }
}

/// Follows an artist, or stops: at Spotify too, when they are a Spotify artist and the person's
/// Spotify is connected.
action follow_artist(a: Artist, followed: Bool = not a.followed) (icon: .bell) {
    a.followed = followed
    let lib = root Library
    if lib.catalogue == "spotify"
        and lib.spotify_state == "connected"
        and a.key.starts_with("spotify:") {
        outside("music.spotify", ["follow", a.key, told(followed)])
    }
}

/// Asks the catalogue for the songs, albums, artists and playlists a query finds.
action search(lib: Library, query: Text) uses time (icon: .search) {
    require query != "" "Type something to search for"
    lib.search_state = "searching"
    lib.search_trouble = ""
    if lib.catalogue == "spotify" {
        outside("music.spotify", ["search", query])
    } else { outside("music.search", query) }
}

/// Asks the catalogue for its home page.
action refresh(lib: Library) uses time (icon: .refresh) {
    lib.home_state = "loading"
    lib.home_trouble = ""
    if lib.catalogue == "spotify" {
        outside("music.spotify", ["home", ""])
    } else { outside("music.home", "") }
}

/// Asks the catalogue for an artist's page.
action refresh_artist(a: Artist) (icon: .refresh) {
    if a.key.starts_with("spotify:") {
        let lib = root Library
        if lib.catalogue == "spotify" {
            outside("music.spotify", ["artist", a.key])
        }
    } else { outside("music.artist", a.key) }
}

/// Asks the catalogue for a playlist's songs.
action open_playlist(p: Playlist) (icon: .refresh, label: "Refresh") {
    if p.key.starts_with("spotify:") {
        outside("music.spotify", ["playlist", p.key])
    } else { outside("music.playlist", p.key) }
}

/// Does what a suggestion on the home page names.
action open_suggestion(lib: Library, row: Suggestion) uses time {
    if row.kind == "track" {
        if let song = lib.tracks.find(t -> t.key == row.target) { play_song(song) }
    } else if row.kind == "album" {
        if row.target.starts_with("spotify:") {
            outside("music.spotify", ["album", row.target])
        } else { outside("music.album", row.target) }
    } else if row.kind == "artist" {
        if row.target.starts_with("spotify:") {
            outside("music.spotify", ["artist", row.target])
        } else { outside("music.artist", row.target) }
    } else if row.kind == "playlist" {
        if row.target.starts_with("spotify:") {
            outside("music.spotify", ["playlist", row.target])
        } else { outside("music.playlist", row.target) }
    }
}

/// Asks for what plays to be sung, into the song's own record.
action lyrics_of(lib: Library, p: playback.Playback) uses time (icon: .quote) {
    if let song = lib.tracks.find(t -> t.id == p.track) {
        if song.lyrics == "" { find_lyrics(song) }
    }
}

/// Looks up the selected song without changing playback.
action find_lyrics(song: Track) uses time (icon: .quote, label: "Find lyrics") {
    outside("music.lyrics", [song.title, song.artist, song.id])
}

/// Says why the player stopped, and where, so the notice names the place and continues there.
/// A stream that stopped partway is first asked for again by itself, once: a source that drops
/// a connection or an address that expired plays on without the person doing anything.
action note_failure(lib: Library, reason: Text, at: Float) uses time {
    if at > 0.0 {
        if let p = lib.playing {
            if p.track != lib.player_retried {
                lib.player_at = at
                retry_stream(lib)
                lib.player_retried = p.track
                return
            }
        }
    }
    lib.player_trouble = reason
    lib.player_at = at
}

/// Asks the catalogue for the song's address again and plays it on from where it stopped: a
/// stream its source stopped serving partway through, or one whose signed address expired,
/// continues from that place rather than beginning again.
action retry_stream(lib: Library) uses time (icon: .refresh, label: "Try again") {
    let at = lib.player_at
    lib.player_trouble = ""
    lib.player_at = 0.0
    lib.player_retried = ""
    if let p = lib.playing {
        if let song = lib.tracks.find(t -> t.id == p.track) {
            playback.remember_position(p, at, now)
            outside("music.stream", song.key)
        }
    }
}

/// Makes a playlist of the person's own: at Spotify too, when it is their catalogue and their
/// Spotify is connected, so the playlist plays there as it does here.
action new_mixtape(lib: Library, name: Text) (icon: .plus, label: "New playlist") {
    require name.trim() != "" "Enter a playlist name"
    let made = lib.mixtapes.insert(Mixtape(name: name.trim()))
    if lib.catalogue == "spotify" and lib.spotify_state == "connected" {
        outside("music.spotify", ["create_playlist", made.name, made.id])
    }
}

/// Adds a song to a mixtape, and to the Spotify playlist it is.
action mixtape_add(m: Mixtape, t: Track) (icon: .list) {
    if m.tracks.any(i -> i.ref == t.id) {
        return
    }
    m.tracks.insert(item_of(t))
    if m.spotify != "" and t.stream.starts_with("spotify:") {
        outside("music.spotify", ["playlist_add", m.spotify, t.stream])
    }
}

/// Adds `song` to `m`, once: what a song dropped on the playlist's row runs.
action mixtape_add_dropped(m: Mixtape, song: Track) {
    mixtape_add(m, song)
}

/// Takes a song out of a mixtape, and out of the Spotify playlist it is.
action mixtape_remove(m: Mixtape, t: Track) (icon: .trash) {
    if let item = m.tracks.find(i -> i.ref == t.id) {
        m.tracks.remove(item)
    } else {
        return
    }
    if m.spotify != "" and t.stream.starts_with("spotify:") {
        outside("music.spotify", ["playlist_remove", m.spotify, t.stream])
    }
}

/// Gives a playlist of the person's another name, at Spotify too when it is a Spotify one.
action rename_mixtape(m: Mixtape, name: Text) (icon: .pencil) {
    require name.trim() != "" "Enter a playlist name"
    if name.trim() == m.name {
        return
    }
    m.name = name.trim()
    send_playlist(m)
}

/// Sets what a playlist says about itself, at Spotify too when it is a Spotify one.
action describe_mixtape(m: Mixtape, description: Text) {
    if m.description == description {
        return
    }
    m.description = description
    send_playlist(m)
}

/// Takes `pl` out of the person's Spotify library: it stays on Spotify, and this account no
/// longer keeps it.
destructive action unsave_playlist(lib: Library, pl: Playlist) (
    icon: .trash,
    label: "Remove Spotify playlist from your library",
    did: "removed a playlist",
) {
    require pl.key.starts_with("spotify:") "Only a Spotify playlist is taken out of Spotify"
    outside("music.spotify", ["unsave_playlist", pl.key])
    lib.playlists.remove(pl)
}

/// Sends a playlist's name and description to Spotify, which is the copy its person reads on
/// their other devices; a playlist that is not Spotify's says nothing.
action send_playlist(m: Mixtape) (label: "Send playlist to Spotify") {
    if m.spotify != "" {
        outside("music.spotify", ["edit_playlist", m.spotify, m.name, m.description])
    }
}

/// Gives a mixtape the cover the person picks.
action pick_cover(m: Mixtape, file: File) (icon: .image) {
    m.cover = file.url
}

/// Sets a mixtape's cover to the picture the person chose.
action set_cover(m: Mixtape, file: File) {
    m.cover = file.url
}

/// Chooses which catalogue the app asks.
action set_catalogue(lib: Library, which: Text) {
    lib.catalogue = which
    if which == "youtube" {
        outside("music.home", "")
    } else if which == "spotify" {
        outside("music.spotify", ["status", ""])
        outside("music.spotify", ["devices", ""])
    }
}

/// Connects the person's Spotify: the page they sign in on is shown in the Spotify section.
action connect_spotify(lib: Library) (icon: .link, label: "Connect Spotify") {
    lib.spotify_state = "connecting"
    lib.spotify_trouble = ""
    outside("music.spotify", ["connect", ""])
}

/// Takes the sign-in the person gave on Spotify's page.
action finish_spotify(lib: Library) (icon: .check, label: "I signed in") {
    outside("music.spotify", ["finish", ""])
}

/// Forgets this device's Spotify sign-in.
action disconnect_spotify(lib: Library) (icon: .x, label: "Disconnect Spotify") {
    outside("music.spotify", ["disconnect", ""])
}

/// Reads the places Spotify plays on.
action spotify_devices(lib: Library) (icon: .speaker, label: "Refresh devices") {
    outside("music.spotify", ["devices", ""])
}

/// Moves what plays to `d`, from the beginning.
action transfer_playback(lib: Library, d: SpotifyDevice) (icon: .play) {
    outside("music.spotify", ["transfer", d.key])
}

/// Plays `uri` on Spotify, where it plays: empty plays what was playing.
action remote_play(lib: Library, uri: Text = "") (icon: .play, label: "Play on Spotify") {
    outside("music.spotify", ["play", uri])
}

/// Pauses what plays on Spotify.
action remote_pause(lib: Library) (icon: .pause, label: "Pause on Spotify") {
    outside("music.spotify", ["pause", ""])
}

/// Plays what follows on Spotify.
action remote_next(lib: Library) (icon: .skip_forward, label: "Next on Spotify") {
    outside("music.spotify", ["next", ""])
}

/// Plays what played before on Spotify.
action remote_previous(lib: Library) (icon: .skip_back, label: "Previous on Spotify") {
    outside("music.spotify", ["previous", ""])
}

/// Reads what plays on Spotify now.
action spotify_now(lib: Library) (icon: .music, label: "What plays on Spotify") {
    outside("music.spotify", ["now", ""])
}

/// Reads what plays next on Spotify: its own queue, which is shown here and never edited here.
action spotify_queue(lib: Library) (icon: .list, label: "Read Spotify's queue") {
    outside("music.spotify", ["queue", ""])
}

/// Puts a song after what plays on Spotify.
action queue_on_spotify(lib: Library, t: Track) (icon: .forward, label: "Add to Spotify's queue") {
    if t.stream.starts_with("spotify:") {
        outside("music.spotify", ["add_to_queue", t.stream])
    }
}

/// Asks Spotify for one more page of what the person keeps there.
action spotify_more(lib: Library, kind: Text) (icon: .chevron_down, label: "More from Spotify") {
    let at = next_of(lib, kind)
    if at > 0 {
        outside("music.spotify", ["saved_page", kind, "{at}"])
    }
}

/// Turns one of the recommendations' switches.
action update_taste(lib: Library, which: Text, on: Bool) {
    if which == "followed_artists" {
        lib.taste.followed_artists = on
    } else if which == "liked_songs" {
        lib.taste.liked_songs = on
    } else if which == "saved_albums" {
        lib.taste.saved_albums = on
    } else if which == "similar_artists" {
        lib.taste.similar_artists = on
    }
}

/// Leaves an artist out of the recommendations, or brings them back.
action dismiss_artist(lib: Library, a: Artist) {
    if lib.taste.dismissed.contains(a.key) {
        lib.taste.dismissed.remove(a.key)
    } else {
        lib.taste.dismissed.add(a.key)
        lib.taste.preferred.remove(a.key)
    }
}

/// Asks for more of an artist.
action prefer_artist(lib: Library, a: Artist) {
    if lib.taste.preferred.contains(a.key) {
        lib.taste.preferred.remove(a.key)
    } else {
        lib.taste.preferred.add(a.key)
        lib.taste.dismissed.remove(a.key)
    }
}

/// Who is signed in to Spotify, and what it lets them do.
fn spotify_account_line(lib: Library) -> Text {
    let account = if lib.spotify_account == "" { "Spotify" } else { lib.spotify_account }
    if lib.spotify_product == "" { account } else { "{account} · {lib.spotify_product}" }
}

/// A device, as a row says it: playing here, or what it is.
fn device_line(d: SpotifyDevice) -> Text {
    if d.active { "Playing here" } else if d.kind != "" { d.kind } else { "Spotify device" }
}

/// A file's name without its extension: what a song opened from a device is called.
fn stem(name: Text) -> Text {
    name.split(".").first() ?? name
}

/// A song's length as people read it.
fn clock(seconds: Int) -> Text {
    let m = seconds / 60
    let s = seconds % 60
    if s < 10 { "{m}:0{s}" } else { "{m}:{s}" }
}

/// A switch as the outside effect carries it.
fn told(flag: Bool) -> Text {
    if flag { "true" } else { "false" }
}

/// Where the next page of what the person keeps in Spotify starts; 0 is none.
fn next_of(lib: Library, kind: Text) -> Int {
    if kind == "tracks" {
        lib.spotify_next_tracks
    } else if kind == "albums" {
        lib.spotify_next_albums
    } else if kind == "playlists" {
        lib.spotify_next_playlists
    } else if kind == "artists" { lib.spotify_next_artists } else { 0 }
}

/// A Spotify queue row's line: who sings it, then the show it is an episode of.
fn queue_line(q: SpotifyQueueItem) -> Text {
    if q.artist != "" and q.album != "" and q.artist != q.album {
        "{q.artist}, {q.album}"
    } else if q.artist != "" { q.artist } else { q.album }
}

/// How many songs a list holds.
fn count_text(n: Int) -> Text {
    if n == 1 { "1 song" } else { "{n} songs" }
}

/// An artist's listeners as people read them.
fn catalogue_label(which: Text) -> Text {
    if which == "spotify" {
        "Spotify"
    } else if which == "off" { "Local files" } else { "YouTube Music" }
}

fn eq_label(preset: Text) -> Text {
    if preset == "bass_boost" {
        "Bass boost"
    } else if preset == "vocal" {
        "Vocal"
    } else if preset == "acoustic" {
        "Acoustic"
    } else if preset == "electronic" {
        "Electronic"
    } else if preset == "late_night" { "Late night" } else { "Flat" }
}

fn repeat_label(mode: Text) -> Text {
    if mode == "all" { "All" } else if mode == "one" { "One" } else { "Off" }
}

/// Whether `lyrics` contains LRC-formatted `[mm:ss]` timestamps.
fn has_lrc_lines(lyrics: Text) -> Bool {
    lyrics.split("\n").any(l -> lrc_seconds(l) >= 0.0)
}

/// Parses an LRC `[mm:ss]` or `[mm:ss.xx]` prefix into seconds, or `-1.0` if none.
fn lrc_seconds(line: Text) -> Float {
    let trimmed = line.trim()
    if not trimmed.starts_with("[") or not trimmed.contains("]") {
        return -1.0
    }
    let stamp = trimmed.split("]").first() ?? ""
    let inner = stamp.slice(1, stamp.len())
    let parts = inner.split(":")
    if parts.len() != 2 {
        return -1.0
    }
    let mins = (parts.at(0) ?? "").to_int() ?? -1
    let sec_part = (parts.at(1) ?? "").split(".").first() ?? ""
    let secs = sec_part.to_int() ?? -1
    if mins < 0 or secs < 0 { -1.0 } else { (mins * 60 + secs).to_float() }
}

/// Returns the lyric text after any leading `[mm:ss]` LRC tag.
fn lrc_words(line: Text) -> Text {
    let trimmed = line.trim()
    if trimmed.starts_with("[") and trimmed.contains("]") {
        let parts = trimmed.split("]")
        (parts.at(1) ?? "").trim()
    } else { trimmed }
}

/// Returns the timestamp of the currently active LRC line at playback position `at` seconds.
fn active_lrc_second(lines: List<Text>, at: Float) -> Float {
    let past = lines.map(l -> lrc_seconds(l)).filter(s -> s >= 0.0 and s <= at)
    past.last() ?? -1.0
}

fn listeners(n: Int) -> Text {
    if n >= 1000000 {
        "{n / 1000000}M monthly listeners"
    } else if n >= 1000 { "{n / 1000}K monthly listeners" } else { "{n} monthly listeners" }
}

/// A song playing, as a person's first listen leaves it: one song of their own in the library,
/// playing on this device, with nothing of the catalogue fetched. The song plays a two-second
/// tone the package ships (`media/first-light.wav`, which `make-scenario-clip.py` writes), so the
/// demo sounds with no network; only the scenario names it, so an install does not carry it.
scenario "a song playing" {
    let lib = root Library
    let song = lib.tracks.insert(
        Track(
            key: "first-light",
            title: "First Light",
            artist: "Ava",
            album: "Morning",
            seconds: 2,
            stream: "pkg:media/first-light.wav",
        ),
    )
    play_song(song)
}

view song_result(song: Track) {
    ui.ListRow(
        title: meta(song).title,
        secondary: row_line(song),
        meta: if song.seconds > 0 { clock(song.seconds) },
        icon: .music,
        mark: if song.liked { .heart },
    )
}

view playlist_result(pl: Playlist) {
    ui.ListRow(
        title: meta(pl).title,
        secondary: pl.subtitle,
        icon: .music,
        meta: if pl.track_count > 0 { "{pl.track_count} tracks" },
    )
}

view songs(lib: Library) {
    state narrowed: Text = ""
    stack(fill, gap: .related, padding: .section) {
        text(place_title("songs"), role: .title)
        row(wrap: true, gap: .tight) {
            ui.Chip("All songs", selected: narrowed == "") {
                on press: set(narrowed, "")
            }
            for f in filters(Track) {
                if f.toggle and f.query != "" {
                    ui.Chip(f.label, selected: narrowed == f.query) {
                        on press: set(narrowed, if narrowed == f.query { "" } else { f.query })
                    }
                }
            }
        }
        track_list(
            lib,
            if narrowed == "" { lib.tracks } else { lib.tracks.matching(narrowed) },
            "No songs here",
        )
    }
}
