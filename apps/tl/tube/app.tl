app so.tilo.tube "YouTube" (
    icon: .circle_play,
    category: .multimedia,
    tagline: "Browses and plays YouTube videos",
    keywords: ["youtube", "video", "videos", "streaming", "watch", "channel", "channels", "subscriptions", "creators", "trending", "filme", "videos ansehen", "kanäle", "kanaele", "kanal", "schauen", "mediathek", "anschauen", "abos", "videoportal"],
    splash_budget: 250,
    schemes: "tube",
)

use so.tilo.playback as playback
use so.tilo.session as session

op "pair"
op "sync"

/// A channel someone publishes videos on. The service writes what it says (its name, handle and
/// numbers); the person's own relation to it is a `Subscription`, so subscribing never depends on
/// what the service last answered.
type Channel (origin: youtube.channel) {
    key: Text merge register
    name: Text
    handle: Text
    subscribers: Int
    avatar: Text
    banner: Text
    description: Text
    verified: Bool
    /// The search that found it, empty for a channel the person's subscriptions or a page
    /// brought in.
    found_for: Text = ""

    search {
        sort name a_z
        hide avatar
        hide banner
        hide found_for
    }
}

/// A video, as the service says it is, with what the person did with it: liked, put on the watch
/// queue, and where they left off (the history entry says that).
type Video (origin: youtube.video) {
    key: Text merge register
    title: Text
    channel_key: Text merge register
    channel_name: Text
    channel_avatar: Text
    views: Int
    published: Time
    /// How long it runs, in seconds.
    duration: Int
    description: Text
    likes: Int
    /// How many people disliked it, as Return YouTube Dislike estimates: zero until it says.
    dislikes: Int = 0
    thumbnail: Text
    /// The community's title for it, when DeArrow names it better than its maker did.
    dearrow_title: Text = ""
    /// The picture the community frames it with, as this device's content address.
    dearrow_thumbnail: Text = ""
    /// The address its bytes play from, as the service answered: empty until it is asked.
    stream: Text
    /// Whether it is a live stream rather than a recording.
    live: Bool
    /// The person liked it.
    liked: Bool
    /// The trending feed listed it.
    trending: Bool = false
    /// The search that found it, empty for a video a feed or a page brought in.
    found_for: Text = ""
    /// How its caption tracks stand: `offered` once the service answered with them, `failed`
    /// when it could not read them, empty until it is asked.
    captions_state: Text = ""
    /// The keys of the videos YouTube plays after it, in its own order.
    plays_next: List<Text>

    search {
        filter liked "Liked" (icon: .thumbs_up)
        filter trending "Trending" (icon: .flame)
        sort published newest
        hide thumbnail
        hide stream
        hide channel_avatar
        hide dearrow_title
        hide dearrow_thumbnail
        hide dislikes
        hide found_for
    }
}

/// A playlist: videos in an order its maker chose. The videos are the client's own, held in the
/// order the playlist lists them, so a page plays and shows them as its maker put them.
type Playlist (origin: youtube.playlist) {
    key: Text merge register
    title: Text
    channel_key: Text merge register
    channel_name: Text
    video_count: Int
    thumbnail: Text
    /// The keys of the videos it holds, in its maker's order: none until the service answered
    /// what it holds.
    video_keys: List<Text>
    /// The search that found it.
    found_for: Text = ""

    search {
        sort title a_z
        hide thumbnail
        hide video_keys
        hide found_for
    }
}

/// A comment someone left on a video, as the service says it is. The origin writes what YouTube
/// answered, keyed by the comment's own id, so asking again refreshes the same rows.
type Comment (origin: youtube.comment) {
    key: Text merge register
    /// The video it was left on, as the service names it.
    video_key: Text merge register
    author: Text
    avatar: Text
    text: Text
    likes: Int
    /// When it was written.
    published: Time
    /// The video's maker pinned it to the top.
    pinned: Bool
    /// The video's maker marked it with a heart.
    hearted: Bool
    /// How many replies it has on YouTube.
    replies: Int

    search {
        sort likes newest
        hide key
    }
}

/// One `SponsorBlock` segment of a video: where it starts and ends, so the player can skip it.
/// The origin writes what the community placed, keyed by where it stands.
type Segment (origin: youtube.segment) {
    key: Text merge register
    /// The video it belongs to, as the service names it.
    video_key: Text merge register
    /// Its kind, as SponsorBlock names it: `sponsor`, `selfpromo`, `interaction`, `intro`,
    /// `outro`, `preview`, `music_offtopic` or `filler`.
    category: Text
    /// Where it starts, in whole seconds.
    start: Int
    /// Where it ends, in whole seconds.
    end: Int
    /// The community votes that place it.
    votes: Int

    search {
        sort start oldest
        hide key
    }
}

/// One caption track a video offers: the language it is in, the name the player's menu shows, and
/// the words the player draws over the picture while it plays.
type Caption (origin: youtube.caption) {
    key: Text merge register
    /// The video it is a track of, as the service names it.
    video_key: Text merge register
    /// Its language code (`en`, `de`), which the player picks it by.
    language: Text
    /// Its name, as YouTube says it in that language (`English`).
    label: Text
    /// Whether YouTube generated it from the speech rather than the maker writing it.
    automatic: Bool
    /// Its words as a WebVTT document, empty until the service answered them.
    vtt: Text = ""
    /// Why its words could not be read; empty while they stand.
    trouble: Text = ""

    search {
        sort label a_z
        hide vtt
        hide trouble
    }
}

/// A reply a member wrote to a comment: the workspace's own, kept beside the comment it answers,
/// since YouTube does not let an app post as the person. Each names who wrote it, so only they
/// take it back.
type Reply {
    /// The comment it answers, as the service names it.
    comment: Text merge register
    /// The video the comment is on.
    video: Text
    text: Text
    /// Who wrote it. Empty for a reply the native app kept, which stays the workspace's.
    member: Option<Actor> = .none
    said: Time
}

/// A channel the person subscribed to, by its key: membership, so two people subscribing at once
/// keep it once, and the feed reads the channels' videos.
type Subscription {
    /// The channel's key, as the service names it.
    key: Text merge register
    name: Text

    search {
        sort name a_z
    }
}

/// One video someone put on the workspace's watch queue. A collection keeps the order its items
/// were placed in, so the queue is played in the order the videos were put on it, oldest first.
type QueuedVideo {
    /// The video's key, as the service names it.
    key: Text merge register
}

/// How one member likes to watch. Each member's own record: it follows them to every device, and
/// a view reads the record of the person looking at it. What a player sets for one window — the
/// speed it plays at and the captions it shows — is the window's own state, not this record.
type PlaybackPrefs {
    member: Actor
    /// Play the next video the session holds when this one ends.
    autoplay: Bool = false
    /// The tallest picture they want, as YouTube names it (`1080p`, `720p`, `480p`), or `auto`
    /// for the best that fits.
    quality: Text = "auto"
    /// Skip the segments SponsorBlock marks, as they play.
    sponsorblock: Bool = true
    /// Show the community's titles and pictures where DeArrow has them.
    dearrow: Bool = true
    /// Show the community's titles where DeArrow has them, when DeArrow is on at all.
    dearrow_titles: Bool = true
    /// Show the community's pictures where DeArrow has them, when DeArrow is on at all.
    dearrow_thumbnails: Bool = true
    /// How each kind of marked segment is handled, by the kind SponsorBlock names: `skip`,
    /// `show` (marked with a Skip button, never skipped on its own) or `disabled`. A kind left
    /// out is skipped.
    segments: Map<Text>
    /// Show how many people disliked a video, as Return YouTube Dislike estimates it.
    dislikes: Bool = true
    /// Show the comments under a video.
    comments: Bool = true
    /// How fast the player here plays a video, kept with the member so the next video starts at
    /// the same speed.
    speed: Float = 1.0
    /// Preferred player layout: `standard`, `theatre`, or `mini`.
    player_mode: Text = "standard"
}

/// One video the person watched: when, and where they left off. Watched again, it moves to the
/// front rather than appearing twice. An entry is read by its author alone (`readers: author`):
/// what a member watched is sealed to their own devices, and no other member lists, finds or
/// reads it.
type WatchEntry (readers: author) {
    /// The video's key, as the service names it.
    key: Text merge register
    title: Text
    channel_name: Text
    /// Who watched it. Empty for an entry an imported history carried before this one recorded
    /// members: it is the importer's, and watching the video again names them.
    member: Option<Actor> = .none
    watched: Time
    /// How far in they were, as a share of its length; zero when they watched it to the end.
    progress: Float = 0.0
    /// Where the app before this one left an unfinished video, in milliseconds: the share above
    /// needs the video's length, which nothing knows until the service answers about it.
    left_ms: Int = 0

    search {
        sort watched newest
        hide progress
        hide member
    }
}

/// One Grayjay device this client is paired with. Grayjay names a device by its key, and shows
/// that key as the fingerprint the person compares on both ends; the pairing code that opened
/// the pairing is used by the one handshake and kept nowhere.
type PairedDevice {
    /// The device's key, as Grayjay shows it when both ends compare fingerprints.
    key: Text merge register
    name: Text
    /// Where the device answers: what its pairing invite said.
    addresses: List<Text>
    port: Int
    /// Whether the person approved it here. A device that waits syncs nothing.
    approved: Bool = false
    /// Whether the person revoked it here. Its key pairs no more.
    revoked: Bool = false
    approved_at: Time = Time("1970-01-01T00:00:00Z")
    /// When it last exchanged with this client; the epoch until it ever did.
    last_synced: Time = Time("1970-01-01T00:00:00Z")
    /// Why its last exchange failed, in Grayjay's words; empty while it stands well.
    last_error: Text = ""
}

/// What a pairing asks this device's Grayjay bridge for: the invite Grayjay's Sync screen shows.
type GrayjayPairAsk {
    invite: Text
}

/// What an exchange asks it for: the approved devices, and this client's subscriptions.
type GrayjaySyncAsk {
    peers: List<GrayjayPeer>
    subscriptions: List<GrayjaySubscription>
}

/// A device as the bridge names it. Its key is not named `id`: a record's `id` is the
/// resource's own, which a device as the bridge names is not.
type GrayjayPeer {
    key: Text
    name: Text
    addresses: List<Text>
    port: Int
}

/// A subscription as both apps carry it.
type GrayjaySubscription {
    url: Text
    name: Text
}

/// How a Grayjay job stands, as the bridge reports it.
type GrayjayJob {
    state: Text
    answer: Text
    error: Text = ""
}

/// One device's exchange, as the bridge reports it.
type GrayjayOutcome {
    key: Text
    ok: Bool
    error: Text = ""
}

/// What an exchange read from the devices that answered.
type GrayjayRead {
    peers: List<GrayjayOutcome>
    subscriptions: List<GrayjaySubscription>
    history: List<Text>
}

/// What the client holds: the channels, videos and playlists the service answered with, the
/// person's subscriptions, their watch history, and how the last search stands.
///
/// It keeps the workspace's watch queue, and each member's playback preferences.
///
/// YouTube keeps no account of the person's, so this client is the record its answers stand in:
/// the service keeps how it stands, and how its last search or feed came out, in step here.
type YouTube (origin: youtube.client, label: "YouTube", noun: "channel") {
    /// What the client is called. A root with no text of its own is named by the first text it
    /// holds, so without this the client would be called after the first channel it holds: the
    /// fetch actions and the scenarios write it once, and it names the client from then on.
    title: Text = "YouTube"
    channels: Collection<Channel>
    videos: Collection<Video>
    playlists: Collection<Playlist>
    subscriptions: Collection<Subscription>
    /// The workspace's queue of videos to watch, oldest first.
    queue: Collection<QueuedVideo>
    history: Collection<WatchEntry>
    /// Whether a person deleted their history: an earlier history is not imported over it, since
    /// the delete is theirs to keep.
    history_cleared: Bool = false
    /// The comments the service answered with, by the comment's own id.
    comments: Collection<Comment>
    /// The SponsorBlock segments the service answered with, by where each stands.
    segments: Collection<Segment>
    /// The caption tracks the service answered with, by the video and the language each.
    captions: Collection<Caption>
    /// The comments the person liked, by the comment's key: their own, kept with the workspace.
    liked_comments: Set<Text>
    /// The replies members wrote to comments: the workspace's own, since YouTube lets no app post
    /// as the person.
    replies: Collection<Reply>
    /// Each member's own playback preferences.
    playback: Collection<PlaybackPrefs>
    /// What plays, and where it stands: the shared session, which the player, the shell's live
    /// card and every device read. Tube's watch page and the player's own controls act on it.
    playing: Option<playback.Playback>
    /// Every session this app made, kept as the resources they are; `playing` names the one.
    sessions: Collection<playback.Playback>
    /// What the last search asks for, as it was typed.
    search_text: Text = ""
    /// Which kinds the last search shows: `all`, `video`, `channel` or `playlist`.
    search_kind: Text = "all"
    /// How long the videos it finds run: `any`, `short` (under four minutes), `medium` (four to
    /// twenty) or `long` (over twenty).
    search_length: Text = "any"
    /// How recent they are: `any`, `hour`, `today`, `week`, `month` or `year`.
    search_published: Text = "any"
    /// How the search of `search_text` stands: `searching`, `done`, `failed` or empty.
    search_state: Text = ""
    /// Why the last search failed; empty while it went through.
    search_trouble: Text = ""
    /// How the subscriptions feed stands: `loading`, `done`, `failed` or empty.
    feed_state: Text = ""
    /// Why the client is not in step now: YouTube cannot be reached, or what it said could not
    /// be saved; empty while it is.
    trouble: Text = ""
    /// What the app last did, in a line the person reads and may close: a link copied, a
    /// segment skipped, a link that names nothing.
    notice: Text = ""
    /// Whether YouTube answered the last time it was asked.
    online: Bool = true
    /// The Grayjay devices this client is paired with, waiting or approved.
    devices: Collection<PairedDevice>
    /// The Grayjay operation under way: `pair` or `sync`, empty when none is.
    sync_working: Text = ""
    /// The job that operation runs as, empty when none is.
    sync_job: Text = ""
    /// What the last exchange did, in a line the person reads.
    sync_notice: Text = ""
    /// Why the last pairing or exchange could not go through.
    sync_trouble: Text = ""
    /// Whether a device has ever synced, so the timer has something to continue.
    sync_started: Bool = false
}

root YouTube

default view feed for YouTube

default view channel_page for Channel

default view video_page for Video

default view playlist_page for Playlist

default view watched_page for WatchEntry

row view video_row for Video

row view channel_row for Channel

row view watch_row for WatchEntry

/// A count as people read one: 1.9M, 840K, 512. The tenth is left out when it is zero: 210K,
/// not 210.0K.
fn count_text(n: Int) -> Text {
    if n >= 1000000000 {
        tenths(n / 100000000, "B")
    } else if n >= 1000000 {
        tenths(n / 100000, "M")
    } else if n >= 1000 { tenths(n / 100, "K") } else { "{n}" }
}

/// `tenths` tenths of a unit, as a whole number and its tenth: 19 is "1.9", 21 is "2.1", and
/// 210 is "21" rather than "21.0".
fn tenths(tenths: Int, suffix: Text) -> Text {
    if tenths % 10 == 0 { "{tenths / 10}{suffix}" } else { "{tenths / 10}.{tenths % 10}{suffix}" }
}

/// How many people watched it.
fn views_text(n: Int) -> Text {
    if n == 1 { "1 view" } else { "{count_text(n)} views" }
}

/// How many people follow the channel.
fn subscribers_text(n: Int) -> Text {
    if n == 1 { "1 subscriber" } else { "{count_text(n)} subscribers" }
}

/// A number as two digits: the minutes and seconds of a length.
fn two(n: Int) -> Text {
    if n < 10 { "0{n}" } else { "{n}" }
}

/// How long a video runs, as a player reads it: 4:32, 1:02:14.
fn clock(secs: Int) -> Text {
    if secs >= 3600 {
        "{secs / 3600}:{two(secs % 3600 / 60)}:{two(secs % 60)}"
    } else { "{secs / 60}:{two(secs % 60)}" }
}

/// Whether the person subscribed to the channel.
fn subscribed(yt: YouTube, c: Channel) -> Bool {
    yt.subscriptions.any(s -> s.key == c.key)
}

/// `who`'s own history: the entries they watched, and the ones carried from before this app
/// recorded members, newest first.
fn my_history(yt: YouTube, who: Actor) -> List<WatchEntry> {
    yt.history.filter(h -> h.member == .some(who) or h.member == .none).sort_by(.watched, desc)
}

/// The entry of `who`'s own history that says when they watched the video, if they did.
fn watched_before(yt: YouTube, who: Actor, v: Video) -> Option<WatchEntry> {
    yt.history.find(h -> h.key == v.key and (h.member == .some(who) or h.member == .none))
}

/// How far into `v` the person was, as a share of its length: what this app recorded, or where
/// the app before it left the video in milliseconds, once the service knows the length.
fn left_at(h: WatchEntry, v: Video) -> Float {
    if h.progress > 0.0 {
        h.progress
    } else if h.left_ms > 0 and v.duration > 0 {
        (h.left_ms.to_float() / 1000.0 / v.duration.to_float()).clamp(0.0, 1.0)
    } else { 0.0 }
}

/// Whether the video is on the workspace's watch queue.
fn queued(yt: YouTube, key: Text) -> Bool {
    yt.queue.any(q -> q.key == key)
}

/// The queue's videos, in the order they were put on it.
fn queue_videos(yt: YouTube) -> List<Video> {
    yt.queue.flat_map(q -> yt.videos.filter(v -> v.key == q.key))
}

/// How `who` likes to watch, when they said: a member who set nothing reads nothing here, and
/// every default holds.
fn prefs_for(yt: YouTube, who: Actor) -> Option<PlaybackPrefs> {
    yt.playback.find(p -> p.member == who)
}

/// The playlist's videos, in its maker's order: the ones the client holds, by the keys it lists.
fn playlist_videos(yt: YouTube, p: Playlist) -> List<Video> {
    p.video_keys.flat_map(key -> yt.videos.filter(v -> v.key == key))
}

/// The tallest picture `who` wants a video played at, as YouTube names it: `auto` when they
/// chose nothing.
fn quality_of(yt: YouTube, who: Actor) -> Text {
    prefs_for(yt, who)?.quality ?? "auto"
}

/// The video's title as the person reads it: the community's (DeArrow), when they show it and it
/// has one, else its maker's.
fn shown_title(yt: YouTube, v: Video, who: Actor) -> Text {
    let pref = prefs_for(yt, who)
    let shown = (pref?.dearrow ?? true) and (pref?.dearrow_titles ?? true)
    if shown and v.dearrow_title != "" { v.dearrow_title } else { v.title }
}

/// The picture the video is drawn with: the community's when the person shows one and it has
/// one, else its maker's still.
fn shown_picture(yt: YouTube, v: Video, who: Actor) -> Text {
    let pref = prefs_for(yt, who)
    let shown = (pref?.dearrow ?? true) and (pref?.dearrow_thumbnails ?? true)
    if shown and v.dearrow_thumbnail != "" { v.dearrow_thumbnail } else { v.thumbnail }
}

/// The video's comments, most liked first.
fn comments_of(yt: YouTube, key: Text) -> List<Comment> {
    yt.comments.filter(c -> c.video_key == key).sort_by(.likes, desc)
}

/// The replies members wrote to `comment`, oldest first.
fn replies_to(yt: YouTube, comment: Text) -> List<Reply> {
    yt.replies.filter(r -> r.comment == comment).sort_by(.said)
}

/// The caption tracks the video offers, by language, as the player's menu lists them: one YouTube
/// generated from the speech says so.
fn caption_tracks_of(yt: YouTube, v: Video) -> Map<Text> {
    let tracks: Map<Text> = Map<Text>()
    for c in yt.captions.filter(c -> c.video_key == v.key) {
        // A track YouTube generated says so beside its name, in the reader's language.
        let label = if c.automatic { std.say("{c.label} (auto-generated)") } else { c.label }
        tracks.put(c.language, label)
    }
    tracks
}

/// The words of the track in `language`, when the service answered them: what the player draws
/// over the picture.
fn captions_of(yt: YouTube, v: Video, language: Text) -> Text {
    yt.captions.find(c -> c.video_key == v.key and c.language == language)?.vtt ?? ""
}

/// What the player's caption menu says beside its name, and why: the chosen track's words are
/// still loading, the video does not offer it, or neither its tracks nor its words could be read.
fn captions_named(yt: YouTube, v: Video, language: Text) -> Text {
    if language == "" {
        return ""
    }
    if v.captions_state == "failed" {
        return "could not be loaded"
    }
    let tracks = yt.captions.filter(c -> c.video_key == v.key)
    if let c = tracks.find(c -> c.language == language) {
        if c.trouble != "" {
            return "could not be loaded"
        }
        if c.vtt == "" {
            return "loading…"
        }
        return ""
    }
    // The tracks are in and the video offers no such track: the person's chosen language is one
    // this video leaves out.
    if v.captions_state == "offered" and not tracks.is_empty() {
        "not offered by this video"
    } else { "" }
}

/// The videos YouTube plays after `v`, in its order: the ones the client holds, by the keys the
/// service listed.
fn plays_next(yt: YouTube, v: Video) -> List<Video> {
    v.plays_next.flat_map(key -> yt.videos.filter(x -> x.key == key))
}

/// How the segments of `category` are handled, as the person chose: a kind they left alone is
/// skipped.
fn kind_mode(pref: Option<PlaybackPrefs>, category: Text) -> Text {
    match pref {
        .none => "skip",
        .some(held) => held.segments.get(category) ?? "skip",
    }
}

/// The SponsorBlock segment of the video that `at` (a share of its length) falls in, when the
/// person skips the segments of its kind: the one that plays there, if any.
fn segment_at(yt: YouTube, v: Video, at: Float, who: Actor) -> Option<Segment> {
    let pref = prefs_for(yt, who)
    if not (pref?.sponsorblock ?? true) {
        return .none
    }
    let seconds = at * v.duration.to_float()
    yt.segments.find(
        s -> s.video_key == v.key
            and kind_mode(pref, s.category) == "skip"
            and seconds >= s.start.to_float()
            and seconds < s.end.to_float(),
    )
}

/// The segment of the video that `at` falls in whose kind the person chose to see marked: the
/// player offers it a Skip button, and never skips it on its own.
fn segment_offered(yt: YouTube, v: Video, at: Float, who: Actor) -> Option<Segment> {
    let pref = prefs_for(yt, who)
    if not (pref?.sponsorblock ?? true) {
        return .none
    }
    let seconds = at * v.duration.to_float()
    yt.segments.find(
        s -> s.video_key == v.key
            and kind_mode(pref, s.category) == "show"
            and seconds >= s.start.to_float()
            and seconds < s.end.to_float(),
    )
}

/// The kinds SponsorBlock marks, in the order the settings list them.
fn segment_kinds() -> List<Text> {
    ["sponsor", "selfpromo", "interaction", "intro", "outro", "preview", "music_offtopic", "filler"]
}

/// What a kind of segment stands in on the seek bar: the colours SponsorBlock marks its kinds
/// with, so a sponsor read and an intro are told apart at a glance.
fn kind_colour(category: Text) -> Text {
    if category == "sponsor" {
        "#00d400"
    } else if category == "selfpromo" {
        "#ffff00"
    } else if category == "interaction" {
        "#cc00ff"
    } else if category == "intro" {
        "#00ffff"
    } else if category == "outro" {
        "#0202ed"
    } else if category == "preview" {
        "#008fd6"
    } else if category == "music_offtopic" { "#ff9400" } else { "#7a00ff" }
}

/// The segments of `v` whose kinds the person sees marked, as the player draws them on its
/// seek bar: `start|end|colour|label` for each, one after another, in its kind's colour where it
/// plays.
fn segment_marks(yt: YouTube, v: Video, who: Actor) -> Text {
    let pref = prefs_for(yt, who)
    if not (pref?.sponsorblock ?? true) or v.duration <= 0 {
        return ""
    }
    yt.segments
        .filter(s -> s.video_key == v.key and kind_mode(pref, s.category) != "disabled")
        .map(
            s -> "{s.start.to_float() / v.duration.to_float()}|{s.end.to_float() / v.duration.to_float()}|{kind_colour(s.category)}|{kind_name(s.category)}",
        )
        .join(";")
}

/// What a kind of marked segment is, in the settings' words: what the community marks it for.
fn kind_blurb(category: Text) -> Text {
    if category == "sponsor" {
        "Paid promotion, paid referrals and direct advertisements."
    } else if category == "selfpromo" {
        "Unpaid self-promotion, merch and donations."
    } else if category == "interaction" {
        "Asking people to like and subscribe, without other content."
    } else if category == "intro" {
        "An interval without actual content: a pause, an animation or an intro."
    } else if category == "outro" {
        "Credits or the end of the video: endcards and outros."
    } else if category == "preview" {
        "A quick recap of earlier episodes or a preview of what comes next."
    } else if category == "music_offtopic" {
        "The parts of a music video without music, for listening to the music."
    } else {
        "Tangential scenes that only make the video longer."
    }
}

/// What handling `mode` is called, as the settings offer it.
fn mode_name(mode: Text) -> Text {
    if mode == "skip" { "Skip" } else if mode == "show" { "Show" } else { "Off" }
}

/// What a kind of marked segment is called, as a person reads it.
fn kind_name(category: Text) -> Text {
    if category == "sponsor" {
        "Sponsor"
    } else if category == "selfpromo" {
        "Self-promotion"
    } else if category == "interaction" {
        "Interaction"
    } else if category == "intro" {
        "Intro"
    } else if category == "outro" {
        "Outro"
    } else if category == "preview" {
        "Preview"
    } else if category == "music_offtopic" { "Music (off-topic)" } else { "Filler" }
}

/// Which kinds a search shows, as the person narrowed it: `all` shows every kind.
fn shows_kind(yt: YouTube, kind: Text) -> Bool {
    yt.search_kind == "all" or yt.search_kind == kind
}

/// The channels the person follows, as the client holds them, by name: a subscription whose
/// channel has not been fetched yet is not listed here.
fn subscribed_channels(yt: YouTube) -> List<Channel> {
    yt.channels.filter(c -> yt.subscriptions.any(s -> s.key == c.key)).sort_by(.name)
}

/// The videos of the channels the person subscribed to, newest first: the subscriptions feed.
fn subscribed_videos(yt: YouTube) -> List<Video> {
    yt.videos
        .filter(v -> yt.subscriptions.any(s -> s.key == v.channel_key))
        .sort_by(.published, desc)
}

/// The videos the trending feed listed, most watched first.
fn trending_videos(yt: YouTube) -> List<Video> {
    yt.videos.filter(.trending).sort_by(.views, desc)
}

/// What the last search found, of the kind `wanted`: `video`, `channel` or `playlist`.
fn found(yt: YouTube) -> List<Video> {
    yt.videos
        .filter(v -> v.found_for != "" and v.found_for == yt.search_text)
        .sort_by(.published, desc)
}

fn found_channels(yt: YouTube) -> List<Channel> {
    yt.channels.filter(c -> c.found_for != "" and c.found_for == yt.search_text)
}

fn found_playlists(yt: YouTube) -> List<Playlist> {
    yt.playlists.filter(p -> p.found_for != "" and p.found_for == yt.search_text)
}

/// Subscribes to the channel, or unsubscribes: the button says which it will do.
action subscribe(c: Channel, subscribed: Bool = true) (
    icon: .bell,
    did: if subscribed { "subscribed to a creator" } else { "unsubscribed from a creator" },
) {
    let yt = root YouTube
    if subscribed {
        if not yt.subscriptions.any(s -> s.key == c.key) {
            yt.subscriptions.insert(Subscription(key: c.key, name: c.name))
        }
    } else {
        yt.subscriptions.remove_where(s -> s.key == c.key)
    }
}

/// Subscribes to the channel, or takes the subscription back.
action toggle_subscription(c: Channel) (
    label: if subscribed(root YouTube, c) { "Unsubscribe" } else { "Subscribe" },
    icon: .bell,
    on: subscribed(root YouTube, c),
) {
    subscribe(c, not subscribed(root YouTube, c))
}

/// Likes the video, or takes the like back.
action like(v: Video, liked: Bool = not v.liked) (
    label: if v.liked { "Unlike" } else { "Like" },
    icon: .thumbs_up,
    on: v.liked,
    did: if liked { "liked a video" } else { "took back a like" },
) {
    v.liked = liked
}

/// Puts the video on the workspace's watch queue, or takes it off. A video put on it goes after
/// the ones already waiting, so the queue plays in the order people added to it.
action watch_later(
    v: Video,
    saved: Bool (label: "On the watch queue") = not queued(root YouTube, v.key),
) (
    label: if queued(root YouTube, v.key) { "Remove from the queue" } else { "Watch later" },
    icon: .bookmark,
    on: queued(root YouTube, v.key),
    did: if saved { "added a video to the watch queue" } else { "removed a video from the watch queue" },
) {
    let yt = root YouTube
    if saved {
        if not queued(yt, v.key) { yt.queue.insert(QueuedVideo(key: v.key)) }
    } else {
        yt.queue.remove_where(q -> q.key == v.key)
    }
}

/// Plays the queue from its oldest video: what was put on it first plays first, and the rest
/// follow in that order, so autoplay goes on down the queue.
action play_queue(yt: YouTube) uses time (icon: .play, label: "Play all") {
    let videos = queue_videos(yt)
    if let first = videos.first() {
        progress(first, 0.0)
        play_items(yt, videos, first.key)
    }
}

/// Plays the video, whether or not it was played before: the session takes it as its one item,
/// so the player, the live card and the media keys all act on it, and it continues where the
/// person left it.
primary action play(v: Video) uses time (icon: .play) {
    let yt = root YouTube
    progress(v, 0.0)
    play_items(yt, [v], v.key)
}

/// Plays the video from where the person left off, when they did not finish it.
action resume(v: Video) uses time (icon: .play, label: "Resume") {
    let yt = root YouTube
    let left = if let h = watched_before(yt, invoker, v) { left_at(h, v) } else { 0.0 }
    progress(v, left)
    play_items(yt, [v], v.key)
}

/// The session this app plays through: the one it has, or one made now. It is kept both in
/// `playing`, which a view reads, and in `sessions`, so the record is a resource of its own.
action session(yt: YouTube) -> playback.Playback {
    if let held = yt.playing {
        return held
    }
    let made = yt.sessions.insert(playback.Playback())
    yt.playing = .some(made)
    made
}

/// What the session shows of `v`: the app's reading of it, so the live card and another device
/// name the video without reading this app's records.
fn item_of(yt: YouTube, v: Video, who: Actor) -> playback.Item {
    playback.Item(
        ref: v.key,
        title: shown_title(yt, v, who),
        artist: v.channel_name,
        cover: shown_picture(yt, v, who),
        source: v.stream,
        length: v.duration.to_float(),
    )
}

/// Plays `videos` in the session, beginning with `at`'s place: what plays and what follows, so
/// a shared next, the live card and another device move through the same list. The video at
/// `at` continues where it was left.
action play_items(yt: YouTube, videos: List<Video>, at: Text) {
    let p = session(yt)
    let mine = invoker
    let items = videos.map(v -> item_of(yt, v, mine))
    let index = if let chosen = videos.find(v -> v.key == at) {
        videos.index_of(chosen) ?? 0
    } else { 0 }
    playback.play_list(p, items, at: index)
    playback.resume(p, at)
}

/// Plays the video at `quality`, from where it stands: the player's own quality menu, which asks
/// the service for a stream of that picture. The session keeps the item and the place it stood
/// at, so the picture changes without the playhead moving; the address YouTube answers with is
/// the one the player opens next, and `progress` writes it into the session's item.
action play_at_quality(v: Video, quality: Text) (icon: .settings, label: "Playback quality") {
    let yt = root YouTube
    set_quality(yt, quality)
    if v.stream != "" {
        outside("youtube.stream", (v.key, quality))
    }
}

/// When the video reaches its end and the person asked for the next one, the session moves on to
/// what follows it: the queue's next video is watched now, so its place in the history is kept
/// and its bytes are asked for when the service has not answered with them yet.
action autoplay_next(yt: YouTube, p: playback.Playback, share: Float) uses time {
    if share < 0.99 or p.queue.len() < 2 {
        return
    }
    if not (prefs_for(yt, invoker)?.autoplay ?? false) {
        return
    }
    playback.next(p)
    if let v = yt.videos.find(x -> x.key == p.track) { progress(v, 0.0) }
}

/// Records how far into the video the person is, and that they watched it now: it moves to the
/// front of the history, and asks the service for the address its bytes play from when that is
/// not known yet. Starting a video, resuming it and moving the playhead as it plays are one
/// action, so a video has one place it is played from.
action progress(v: Video, at: Float) uses time {
    let yt = root YouTube
    let mine = invoker
    let watched = now
    // A video left within twenty seconds of its end is watched whole, not left at its last
    // second: resuming it starts it again rather than at the credits.
    let kept = if v.duration > 0 and at + 20.0 / v.duration.to_float() >= 1.0 { 0.0 } else { at }
    if let entry = yt.history.find(
            h -> h.key == v.key and (h.member == .some(mine) or h.member == .none),
        ) {
        // An entry the native app's history carried becomes theirs when they watch it again.
        entry.member = .some(mine)
        entry.progress = kept
        entry.left_ms = 0
        entry.watched = watched
        entry.title = v.title
        entry.channel_name = v.channel_name
    } else {
        yt.history.insert(
            WatchEntry(
                key: v.key,
                title: v.title,
                channel_name: v.channel_name,
                member: .some(mine),
                watched: watched,
                progress: kept,
            ),
        )
    }
    if v.stream == "" {
        outside("youtube.stream", (v.key, quality_of(yt, mine)))
    }
    // The address YouTube answered with is what plays: when the person picked another quality,
    // the service writes a new one and the session follows it, so the live card names the stream
    // the player opened.
    if let p = yt.playing {
        if p.track == v.key and p.source != v.stream { playback.set_source(p, v.stream) }
    }
}

/// Skips the SponsorBlock segment the video plays into, at `at` (a share of its length), when the
/// person skips segments: the playhead moves to the segment's end, so a sponsor read or an outro
/// is never watched. The player reports where it got to as it plays, so this is what makes a
/// marked segment skip on its own.
action skip_segment(v: Video, at: Float) uses time (
    icon: .skip_forward,
    label: "Skip the segment",
) {
    let yt = root YouTube
    if let segment = segment_at(yt, v, at, invoker) {
        if v.duration > 0 {
            yt.notice = "Skipped {kind_name(segment.category)} ({clock(segment.start)}–{clock(segment.end)})"
            progress(v, segment.end.to_float() / v.duration.to_float())
        }
    }
}

/// Skips the segment the player offers beside its picture, where the person chose a kind to be
/// marked rather than skipped: the playhead moves to its end.
action skip_marked(v: Video, at: Float) uses time (icon: .skip_forward, label: "Skip the segment") {
    let yt = root YouTube
    if let segment = segment_offered(yt, v, at, invoker) {
        if v.duration > 0 {
            yt.notice = "Skipped {kind_name(segment.category)} ({clock(segment.start)}–{clock(segment.end)})"
            progress(v, segment.end.to_float() / v.duration.to_float())
        }
    }
}

/// Copies a video's link, and says which one it copied.
action copy_link(v: Video) uses clipboard (icon: .link, label: "Copy link") {
    let yt = root YouTube
    let url = "https://youtu.be/{v.key}"
    clipboard.copy(url)
    yt.notice = "Link copied: {url}"
}

/// Closes the notice the app last said.
action dismiss_notice(yt: YouTube) (icon: .x, label: "Dismiss") {
    yt.notice = ""
}

/// Takes one video out of the person's own history.
destructive action forget(v: Video) (
    icon: .trash,
    label: "Delete from history",
    did: "deleted a video from the watch history",
) {
    let yt = root YouTube
    let mine = invoker
    yt.history.remove_where(h -> h.key == v.key and (h.member == .some(mine) or h.member == .none))
}

/// Deletes the person's own watch history, and the entries carried from before it recorded
/// members, which this history shows them; nobody else's.
destructive action delete_history(yt: YouTube) (
    icon: .trash,
    label: "Delete history",
    did: "deleted the watch history",
) {
    let mine = invoker
    yt.history.remove_where(h -> h.member == .some(mine) or h.member == .none)
    // An earlier history is not imported over the delete: it is theirs to keep.
    yt.history_cleared = true
    yt.notice = "Watch history cleared for this profile"
}

/// Asks the service for where the video's bytes play from again, after the player could not show
/// them: the address the client holds is the service's alone to write, and the answer it gives
/// now is what the player opens. The session moves to where the stream stopped, so the fresh
/// address continues there.
action retry_playback(v: Video, at: Float) uses time (icon: .refresh, label: "Try again") {
    let yt = root YouTube
    if let p = yt.playing {
        if p.track == v.key { playback.remember_position(p, at, now) }
    }
    outside("youtube.stream", (v.key, quality_of(yt, invoker)))
}

/// Asks the service for what the playlist holds, in its maker's order.
action refresh_playlist(p: Playlist) (icon: .refresh, label: "Refresh") {
    outside("youtube.playlist", p.key)
}

/// Plays the playlist from its first video, and the rest in its maker's order.
action play_playlist(p: Playlist) uses time (icon: .play, label: "Play all") {
    let yt = root YouTube
    let videos = playlist_videos(yt, p)
    if let first = videos.first() {
        progress(first, 0.0)
        play_items(yt, videos, first.key)
    }
}

/// Opening a playlist asks the service what it holds, when the client does not know yet: a
/// playlist a search found is known by its name and cover alone, and its videos appear once
/// YouTube says them, so a page is never empty until someone presses Refresh.
opened action fetch_on_open(p: Playlist) {
    if p.video_keys.is_empty() and p.video_count > 0 { outside("youtube.playlist", p.key) }
}

/// Opening a video asks the service for what its page shows and the client does not hold yet:
/// where its bytes play from at the person's preferred quality, its comments, the segments
/// SponsorBlock marks, the community's title and picture (DeArrow) and how many people disliked
/// it. Each answer is written by the origin, so one that comes late fills the page it is shown on.
opened action read_on_open(v: Video) {
    let yt = root YouTube
    let mine = invoker
    if v.stream == "" {
        outside("youtube.stream", (v.key, quality_of(yt, mine)))
    }
    outside("youtube.comments", v.key)
    if not yt.segments.any(s -> s.video_key == v.key) { outside("youtube.segments", v.key) }
    if v.dearrow_title == "" { outside("youtube.branding", v.key) }
    if v.dislikes == 0 { outside("youtube.votes", v.key) }
    // The tracks its caption menu offers, and what YouTube plays after it.
    outside("youtube.captions", v.key)
    if v.plays_next.is_empty() { outside("youtube.next", v.key) }
}

/// Has the player show the track in `language`: the words the service answered are written on the
/// track, and the player draws them. Turning captions off asks for nothing.
action choose_captions(v: Video, language: Text) {
    if language != "" {
        outside("youtube.captions", (v.key, language))
    }
}

/// Asks the service for the video's comments again, for what people said since the page opened.
action refresh_comments(v: Video) (icon: .refresh, label: "Refresh comments") {
    outside("youtube.comments", v.key)
}

/// Replies to a comment: the workspace keeps the reply itself, beside the comment it answers,
/// since YouTube lets no app post as the person. Everyone who reads the comment reads the reply.
action reply_to_comment(c: Comment, text: Text) -> Reply uses time (
    icon: .message_square,
    label: "Reply",
    did: "replied to a comment",
) {
    require text != "" "Type something to reply with"
    let yt = root YouTube
    yt.replies.insert(
        Reply(comment: c.key, video: c.video_key, text: text, member: .some(invoker), said: now),
    )
}

/// Takes back a reply the person wrote. A reply the native app kept is the workspace's, and any
/// member may take it back.
destructive action retract_reply(r: Reply) (
    icon: .trash,
    label: "Delete reply",
    did: "retracted a reply",
) {
    require r.member == .some(invoker) or r.member == .none "Only the person who wrote a reply takes it back"
    let yt = root YouTube
    yt.replies.remove_where(x -> x.id() == r.id())
}

/// Each of these keeps one of the person's own playback preferences: the record is theirs, made
/// the first time they set one, and every other member reads their own.
action set_autoplay(yt: YouTube, on: Bool) (icon: .play, label: "Autoplay next video") {
    let mine = invoker
    if let held = yt.playback.find(p -> p.member == mine) {
        held.autoplay = on
    } else {
        let made = yt.playback.insert(PlaybackPrefs(member: mine))
        made.autoplay = on
    }
}

/// The tallest picture the person wants, as YouTube names it; `auto` takes the best that fits.
action set_quality(yt: YouTube, quality: Text) (icon: .settings, label: "Preferred quality") {
    let mine = invoker
    if let held = yt.playback.find(p -> p.member == mine) {
        held.quality = quality
    } else {
        let made = yt.playback.insert(PlaybackPrefs(member: mine))
        made.quality = quality
    }
}

/// Whether the player skips the segments SponsorBlock marks, as they play.
action set_sponsorblock(yt: YouTube, on: Bool) (
    icon: .skip_forward,
    label: "Skip sponsor segments",
) {
    let mine = invoker
    if let held = yt.playback.find(p -> p.member == mine) {
        held.sponsorblock = on
    } else {
        let made = yt.playback.insert(PlaybackPrefs(member: mine))
        made.sponsorblock = on
    }
}

/// Whether a video shows the community's title and picture where DeArrow has them.
action set_dearrow(yt: YouTube, on: Bool) (
    icon: .pen_tool,
    label: "Community titles and pictures",
) {
    let mine = invoker
    if let held = yt.playback.find(p -> p.member == mine) {
        held.dearrow = on
    } else {
        let made = yt.playback.insert(PlaybackPrefs(member: mine))
        made.dearrow = on
    }
}

/// How the segments of one kind are handled: `skip`, `show` or `disabled`.
action set_segment_mode(yt: YouTube, category: Text, mode: Text) (
    icon: .skip_forward,
    label: "A kind of marked segment",
) {
    require segment_kinds().contains(category) "{category} is not a kind SponsorBlock marks"
    require mode == "skip" or mode == "show" or mode == "disabled" "{mode} is not a way to handle a segment"
    let mine = invoker
    if let held = yt.playback.find(p -> p.member == mine) {
        held.segments.put(category, mode)
    } else {
        let made = yt.playback.insert(PlaybackPrefs(member: mine))
        made.segments.put(category, mode)
    }
}

/// Whether a video shows the community's titles where DeArrow has them.
action set_dearrow_titles(yt: YouTube, on: Bool) (icon: .pen_tool, label: "Community titles") {
    let mine = invoker
    if let held = yt.playback.find(p -> p.member == mine) {
        held.dearrow_titles = on
    } else {
        let made = yt.playback.insert(PlaybackPrefs(member: mine))
        made.dearrow_titles = on
    }
}

/// Whether a video shows the community's pictures where DeArrow has them.
action set_dearrow_thumbnails(yt: YouTube, on: Bool) (
    icon: .pen_tool,
    label: "Community pictures",
) {
    let mine = invoker
    if let held = yt.playback.find(p -> p.member == mine) {
        held.dearrow_thumbnails = on
    } else {
        let made = yt.playback.insert(PlaybackPrefs(member: mine))
        made.dearrow_thumbnails = on
    }
}

/// Whether a video shows how many people disliked it, as Return YouTube Dislike estimates it.
action set_dislikes(yt: YouTube, on: Bool) (icon: .thumbs_down, label: "Dislike counts") {
    let mine = invoker
    if let held = yt.playback.find(p -> p.member == mine) {
        held.dislikes = on
    } else {
        let made = yt.playback.insert(PlaybackPrefs(member: mine))
        made.dislikes = on
    }
}

/// Whether a video's page shows its comments.
action set_comments(yt: YouTube, on: Bool) (icon: .message_square, label: "Show comments") {
    let mine = invoker
    if let held = yt.playback.find(p -> p.member == mine) {
        held.comments = on
    } else {
        let made = yt.playback.insert(PlaybackPrefs(member: mine))
        made.comments = on
    }
}

/// How fast the person watches: every video here starts at this speed, on every device.
action set_speed(yt: YouTube, speed: Float) (icon: .gauge, label: "Playback speed") {
    let mine = invoker
    let chosen = speed.clamp(0.25, 2.0)
    if let held = yt.playback.find(p -> p.member == mine) {
        held.speed = chosen
    } else {
        let made = yt.playback.insert(PlaybackPrefs(member: mine))
        made.speed = chosen
    }
}

/// Sets the preferred player layout (`standard`, `theatre`, or `mini`).
action set_player_mode(yt: YouTube, mode: Text) (
    icon: .maximize,
    label: "Player layout",
    did: "changed player layout",
) {
    require mode == "standard" or mode == "theatre" or mode == "mini" "Player layout is standard, theatre or mini"
    let mine = invoker
    if let held = yt.playback.find(p -> p.member == mine) {
        held.player_mode = mode
    } else {
        let made = yt.playback.insert(PlaybackPrefs(member: mine))
        made.player_mode = mode
    }
}

/// Sets the preferred player layout by segmented index (0 = standard, 1 = theatre, 2 = mini).
action set_player_mode_index(yt: YouTube, index: Int) (did: "changed player layout") {
    let mode = player_mode_for(index)
    let mine = invoker
    if let held = yt.playback.find(p -> p.member == mine) {
        held.player_mode = mode
    } else {
        let made = yt.playback.insert(PlaybackPrefs(member: mine))
        made.player_mode = mode
    }
}

/// Seeks the active playback session to a chapter's timestamp in seconds.
action seek_chapter(v: Video, seconds: Float) uses time (
    icon: .bookmark,
    label: "Jump to chapter",
) {
    let yt = root YouTube
    if v.duration <= 0 {
        return
    }
    let share = (seconds / v.duration.to_float()).clamp(0.0, 1.0)
    let p = session(yt)
    if p.track != v.key { play(v) }
    playback.seek(p, place: share)
    progress(v, share)
}

/// Clears all videos from the Watch Later queue.
destructive action clear_watch_queue(yt: YouTube) (
    icon: .trash,
    label: "Clear queue",
    did: "cleared watch later queue",
) {
    require not yt.queue.is_empty() "The watch queue is already empty"
    let held = yt.queue.map(q -> q)
    for q in held {
        yt.queue.remove(q)
    }
}

fn player_mode_index(mode: Text) -> Int {
    if mode == "theatre" { 1 } else if mode == "mini" { 2 } else { 0 }
}

fn player_mode_for(index: Int) -> Text {
    if index == 1 { "theatre" } else if index == 2 { "mini" } else { "standard" }
}

/// Extracts chapter lines (lines starting with `mm:ss` or `hh:mm:ss`) from a video description.
fn description_chapters(description: Text) -> List<Text> {
    description.split("\n").map(l -> l.trim()).filter(l -> chapter_seconds(l) >= 0.0)
}

/// Parses a leading `mm:ss` or `hh:mm:ss` timestamp from a chapter line into seconds, or `-1.0`.
fn chapter_seconds(line: Text) -> Float {
    let token = line.trim().split(" ").first() ?? ""
    let parts = token.split(":")
    if parts.len() == 2 {
        let m = (parts.at(0) ?? "").to_int() ?? -1
        let s = (parts.at(1) ?? "").to_int() ?? -1
        if m >= 0 and s >= 0 and s < 60 { (m * 60 + s).to_float() } else { -1.0 }
    } else if parts.len() == 3 {
        let h = (parts.at(0) ?? "").to_int() ?? -1
        let m = (parts.at(1) ?? "").to_int() ?? -1
        let s = (parts.at(2) ?? "").to_int() ?? -1
        if h >= 0 and m >= 0 and m < 60 and s >= 0 and s < 60 {
            (h * 3600 + m * 60 + s).to_float()
        } else { -1.0 }
    } else { -1.0 }
}

/// Returns the human-readable title after the leading timestamp in a chapter line.
fn chapter_title(line: Text) -> Text {
    let trimmed = line.trim()
    let token = trimmed.split(" ").first() ?? ""
    let rest = trimmed.slice(token.len(), trimmed.len()).trim()
    if rest.starts_with("-") or rest.starts_with("–") or rest.starts_with("—") {
        rest.slice(1, rest.len()).trim()
    } else if rest == "" { token } else { rest }
}

/// Returns the start second of the chapter currently playing at `at` seconds.
fn active_chapter_second(lines: List<Text>, at: Float) -> Float {
    let past = lines.map(l -> chapter_seconds(l)).filter(s -> s >= 0.0 and s <= at)
    past.last() ?? -1.0
}

/// Pairs a Grayjay device from the invite its Sync screen shows. The invite carries where the
/// device answers and the one-time code that opens the pairing; the device is recorded waiting
/// for the person's approval, which is what lets it read and write anything here.
destructive action pair_device(yt: YouTube, invite: Text) (
    icon: .link,
    label: "Pair a Grayjay device",
) {
    require yt.sync_job == "" "A Grayjay operation is running already"
    require invite.trim() != "" "Paste the invite first"
    yt.sync_trouble = ""
    yt.sync_notice = ""
    match engine.start(
        "pair",
        json.encode(GrayjayPairAsk(invite: invite.trim())),
        done: j -> grayjay_ended(yt, j),
    ) {
        .err(why) => {
            yt.sync_trouble = why
        }
        .ok(job) => {
            yt.sync_job = job
            yt.sync_working = "pair"
        }
    }
}

/// Approves a device that paired: Grayjay shows the same fingerprint on both ends.
action approve_device(yt: YouTube, device: PairedDevice) uses time (
    icon: .shield_check,
    label: "Approve device",
) {
    require not device.approved "This device is approved already"
    require not device.revoked "This device was revoked here: pair it again first"
    device.approved = true
    device.approved_at = now
    device.last_error = ""
    yt.sync_trouble = ""
    yt.sync_notice = "Device approved. Its subscriptions and watch history sync from here."
}

/// Revokes a device: its key can no longer read or write anything here.
destructive action revoke_device(yt: YouTube, device: PairedDevice) uses time (
    icon: .trash,
    label: "Revoke device",
) {
    device.revoked = true
    device.approved = false
    device.last_error = ""
    yt.sync_notice = "Device revoked. Its key can no longer sync."
}

/// Exchanges with every approved device now: reads the subscriptions and watch history Grayjay
/// holds, and sends this client's subscriptions that way.
action sync_devices(yt: YouTube) uses time (icon: .refresh, label: "Sync now") {
    require yt.sync_job == "" "A Grayjay operation is running already"
    yt.sync_trouble = ""
    yt.sync_notice = ""
    match start_exchange(yt) {
        .err(why) => {
            yt.sync_trouble = why
        }
        .ok(job) => {
            yt.sync_job = job
            yt.sync_working = "sync"
        }
    }
}

/// The approved devices are exchanged with on the timer, as Grayjay's own app does while it is
/// open, so what either app adds reaches the other without anyone pressing. Nothing runs until
/// a person has synced once by hand.
action auto_sync(yt: YouTube) uses time {
    if not yt.sync_started or yt.sync_job != "" {
        return
    }
    if not yt.devices.any(d -> d.approved and not d.revoked) {
        return
    }
    match start_exchange(yt) {
        .err(_) => {}
        .ok(job) => {
            yt.sync_job = job
            yt.sync_working = "sync"
        }
    }
}

/// Starts the exchange with the devices approved here; answers the job, or why none started.
fn start_exchange(yt: YouTube) -> Result<Text, Text> {
    let approved = yt.devices.filter(d -> d.approved and not d.revoked)
    if approved.is_empty() {
        return .err("Approve a Grayjay device first")
    }
    let peers: List<GrayjayPeer> = approved.map(
        d -> GrayjayPeer(key: d.key, name: d.name, addresses: d.addresses, port: d.port),
    )
    engine.start(
        "sync",
        json.encode(GrayjaySyncAsk(peers: peers, subscriptions: shared_subscriptions(yt))),
        done: j -> grayjay_ended(yt, j),
    )
}

/// The Grayjay operation ended: a pairing keeps the device it made, an exchange what it
/// brought, and a failure or a stop says so in the window.
action grayjay_ended(yt: YouTube, j: host.Job) uses time {
    if yt.sync_job != j.id {
        return
    }
    let working = yt.sync_working
    yt.sync_job = ""
    yt.sync_working = ""
    match json.decode<GrayjayJob>(j.detail) {
        .err(why) => {
            yt.sync_trouble = why
        }
        .ok(state) => {
            if j.state == .done {
                if working == "pair" {
                    keep_paired(yt, state.answer)
                } else { keep_exchange(yt, state.answer) }
            } else if j.state == .failed {
                yt.sync_trouble = if state.error == "" {
                    "The Grayjay operation failed."
                } else { state.error }
            } else if j.state == .cancelled {
                yt.sync_notice = "The Grayjay operation was stopped."
            }
        }
    }
}

/// Keeps the device a pairing made, waiting for the person's approval: the fingerprint beside
/// it is what Grayjay shows on the other end.
action keep_paired(yt: YouTube, answer: Text) {
    match json.decode<GrayjayPeer>(answer) {
        .err(why) => {
            yt.sync_trouble = why
        }
        .ok(peer) => {
            if let known = yt.devices.find(d -> d.key == peer.key) {
                known.name = peer.name
                known.addresses = peer.addresses
                known.port = peer.port
                if known.revoked {
                    yt.sync_trouble = "That device was revoked here: pair it again from its Sync screen."
                } else {
                    known.approved = false
                    known.last_error = ""
                    yt.sync_notice = "Device authenticated. Check its fingerprint and approve it."
                }
            } else {
                yt.devices.insert(
                    PairedDevice(
                        key: peer.key,
                        name: peer.name,
                        addresses: peer.addresses,
                        port: peer.port,
                    ),
                )
                yt.sync_notice = "Device authenticated. Check its fingerprint and approve it."
            }
        }
    }
}

/// Keeps what an exchange came to: how each device stands, the subscriptions the other apps
/// hold, and the videos they watched.
action keep_exchange(yt: YouTube, answer: Text) uses time {
    match json.decode<GrayjayRead>(answer) {
        .err(why) => {
            yt.sync_trouble = why
        }
        .ok(read) => {
            let failed = read.peers.count(p -> not p.ok)
            for outcome in read.peers {
                if let d = yt.devices.find(d -> d.key == outcome.key) {
                    if outcome.ok {
                        d.last_synced = now
                        d.last_error = ""
                    } else {
                        d.last_error = outcome.error
                    }
                }
            }
            let added = 0
            for one in read.subscriptions {
                let key = channel_key_of(one.url)
                if key != "" and not yt.subscriptions.any(x -> x.key == key) {
                    let name = if one.name != "" and one.name != one.url { one.name } else { key }
                    yt.subscriptions.insert(Subscription(key: key, name: name))
                    added = added + 1
                }
            }
            let watched = 0
            for url in read.history {
                let key = video_key_of(url)
                if key != "" and not yt.history.any(h -> h.key == key) {
                    let known = yt.videos.find(v -> v.key == key)
                    yt.history.insert(
                        WatchEntry(
                            key: key,
                            title: known?.title ?? key,
                            channel_name: known?.channel_name ?? "",
                            watched: now,
                        ),
                    )
                    watched = watched + 1
                }
            }
            yt.sync_started = true
            let subs = new_text(added, "subscription")
            let videos = new_text(watched, "watched video")
            if failed == 0 {
                yt.sync_notice = if added == 0 and watched == 0 {
                    "Grayjay and this client are in step."
                } else { "Synced: {subs} and {videos} came in." }
            } else {
                yt.sync_notice = "{failed} of {read.peers.len()} devices did not exchange."
            }
        }
    }
}

/// `n` of a thing, as a person reads it: `1 new subscription`, `3 new subscriptions`.
fn new_text(n: Int, thing: Text) -> Text {
    if n == 1 { "1 new {thing}" } else { "{n} new {thing}s" }
}

/// This client's subscriptions as Grayjay carries them.
fn shared_subscriptions(yt: YouTube) -> List<GrayjaySubscription> {
    yt.subscriptions.map(s -> grayjay_subscription(yt, s))
}

/// One subscription as Grayjay carries it: the channel's URL, and its name.
fn grayjay_subscription(yt: YouTube, s: Subscription) -> GrayjaySubscription {
    let known = yt.channels.find(c -> c.key == s.key)
    let url = if let c = known { grayjay_channel_url(c.handle) } else { "" }
    // A subscription to a channel YouTube has not described yet goes by its key, which
    // YouTube resolves as well.
    let at = if url == "" { "https://youtube.com/{s.key}" } else { url }
    GrayjaySubscription(url: at, name: s.name)
}

/// The address Grayjay knows a channel by: YouTube's own URL for it.
fn grayjay_channel_url(handle: Text) -> Text {
    let path = youtube_path(handle)
    if path == "" { "" } else if path.len() <= 232 { "https://youtube.com/{path}" } else { "" }
}

/// What a YouTube address names after the site's own address; empty for another site or a bare
/// handle, which a channel's `handle` may be.
fn youtube_path(url: Text) -> Text {
    let trimmed = url.trim()
    for prefix in ["https://youtube.com/", "https://www.youtube.com/", "https://m.youtube.com/"] {
        if trimmed.starts_with(prefix) {
            return trimmed.slice(prefix.len(), trimmed.len())
        }
    }
    // A bare handle is a channel's `handle`; an address of another site is no YouTube channel.
    if trimmed.contains("://") or trimmed.starts_with("www.") { "" } else { trimmed }
}

/// The channel a Grayjay subscription names, as this client keys one: `UC…` for a channel URL,
/// `@name` for a handle.
fn channel_key_of(url: Text) -> Text {
    let path = youtube_path(url)
    if path.starts_with("channel/") {
        let key = path.slice("channel/".len(), path.len())
        if key.len() > 0 and key.len() <= 64 { key } else { "" }
    } else if path.len() > 0 and path.len() <= 232 { path } else { "" }
}

/// The video a watched URL names, as this client keys one.
fn video_key_of(url: Text) -> Text {
    let trimmed = url.trim()
    for prefix in [
        "https://youtube.com/watch?v=",
        "https://www.youtube.com/watch?v=",
        "https://m.youtube.com/watch?v=",
        "https://youtu.be/",
    ] {
        if trimmed.starts_with(prefix) {
            let rest = trimmed.slice(prefix.len(), trimmed.len())
            let key = rest.split("&").first() ?? ""
            if key.len() > 0 and key.len() <= 64 {
                return key
            }
            return ""
        }
    }
    ""
}

/// The Grayjay link in a line: what it is doing, what it last did, or why it could not.
fn grayjay_summary(yt: YouTube) -> Text {
    if yt.sync_trouble != "" {
        return yt.sync_trouble
    }
    if yt.sync_working == "pair" {
        return "Pairing with the device…"
    }
    if yt.sync_working == "sync" {
        return "Syncing with the approved devices…"
    }
    if yt.sync_notice != "" {
        return yt.sync_notice
    }
    if yt.devices.any(d -> d.approved and not d.revoked) {
        return "Approved devices are ready to sync."
    }
    if yt.devices.any(d -> not d.approved and not d.revoked) {
        return "A device waits for your approval."
    }
    "Paste a Grayjay invite to add your first device."
}

/// How one device's last exchange went, as its row says.
fn grayjay_device_note(d: PairedDevice) -> Text {
    if d.last_error != "" {
        return d.last_error
    }
    if d.last_synced == Time("1970-01-01T00:00:00Z") {
        "Not synced yet"
    } else { "Last synced {d.last_synced}" }
}

/// The approved devices are exchanged with every five minutes, as Grayjay's own app does while
/// it is open.
trigger sync_grayjay(yt: YouTube) every 5m: auto_sync(yt)

/// Searches YouTube: the service answers with channels, playlists and videos, written where the
/// search view lists them. The answer arrives through the platform's network, never the app's.
action search(yt: YouTube, query: Text = yt.search_text) (icon: .search) {
    require query != "" "Type something to search for"
    if yt.title == "" {
        yt.title = "YouTube"
    }
    yt.search_text = query
    yt.search_state = "searching"
    yt.search_trouble = ""
    // The filters the person set travel with the search: YouTube answers narrowed, so a search for
    // a kind, a length or a period comes back as that, never as everything the words find.
    outside("youtube.search", (query, yt.search_kind, yt.search_length, yt.search_published))
}

/// Narrows the search to the kinds the person chose: `all`, `video`, `channel` or `playlist`.
/// What the service found is kept, and the page shows the kind chosen alone, as the old chips
/// did; asking again is the search field's, which carries the kind with it.
action filter_search(yt: YouTube, kind: Text) (icon: .list_filter, label: "Filter the search") {
    require kind == "all" or kind == "video" or kind == "channel" or kind == "playlist" "{kind} is not a kind of result"
    yt.search_kind = kind
}

/// Narrows the search to how long its videos run: `any`, `short`, `medium` or `long`.
action filter_length(yt: YouTube, length: Text) (icon: .clock, label: "Filter by length") {
    require length == "any" or length == "short" or length == "medium" or length == "long" "{length} is not a length"
    yt.search_length = length
    if yt.search_text != "" { search(yt, yt.search_text) }
}

/// Narrows the search to how recent its results are: `any`, `hour`, `today`, `week`, `month` or
/// `year`.
action filter_published(yt: YouTube, published: Text) (icon: .calendar, label: "Filter by date") {
    require published == "any"
        or published == "hour"
        or published == "today"
        or published == "week"
        or published == "month"
        or published == "year" "{published} is not a period"
    yt.search_published = published
    if yt.search_text != "" { search(yt, yt.search_text) }
}

/// Leaves the search the feed is showing for the place the person chose: the results stay where
/// the service wrote them (found again by the query that found them), and the client shows the
/// place chosen.
action end_search(yt: YouTube) (label: "Leave search") {
    applies yt.search_state != "" "No search is showing"
    yt.search_state = ""
}

/// Asks the service for the newest videos of each subscribed channel: what the subscriptions feed
/// shows.
action refresh_feed(yt: YouTube) (icon: .refresh, label: "Refresh") {
    if yt.title == "" {
        yt.title = "YouTube"
    }
    yt.feed_state = "loading"
    outside("youtube.subscriptions", yt.subscriptions.map(s -> s.key))
}

/// Asks the service for the channel's videos.
action refresh_channel(c: Channel) (icon: .refresh, label: "Refresh") {
    outside("youtube.channel", c.key)
}

/// Asks the service for the videos it lists as trending.
action load_trending(yt: YouTube) (icon: .flame, label: "Refresh trending") {
    if yt.title == "" {
        yt.title = "YouTube"
    }
    outside("youtube.trending", "")
}

/// What a `tube:` link names after `prefix` (`tube:watch?v=`), or empty when it names something
/// else.
fn link_after(link: Text, prefix: Text) -> Text {
    if link.starts_with(prefix) { link.slice(prefix.len(), link.len()) } else { "" }
}

/// Opens a link of the scheme this client claims: the video (`tube:watch?v=<key>`), channel
/// (`tube:channel?key=<key>`) or playlist (`tube:playlist?key=<key>`) it names, or the search it
/// asks for (`tube:search?q=<query>`). A shell hands a link here whether or not a window of the
/// client is open, and what this returns opens in the window. The host publishes it as the
/// system's `open-link` on the client's root, which is what a shell hands a link to.
action open_link(yt: YouTube, link: Text) -> host.Resource {
    let video = link_after(link, "tube:watch?v=")
    if video != "" {
        if let v = yt.videos.find(x -> x.key == video) {
            return v
        }
    }
    let channel = link_after(link, "tube:channel?key=")
    if channel != "" {
        if let c = yt.channels.find(x -> x.key == channel) {
            return c
        }
    }
    let playlist = link_after(link, "tube:playlist?key=")
    if playlist != "" {
        if let p = yt.playlists.find(x -> x.key == playlist) {
            return p
        }
    }
    let query = link_after(link, "tube:search?q=")
    if query != "" { search(yt, query) }
    // A link that names nothing the client holds shows the client itself rather than a window
    // that took nothing, and says what is gone.
    if video != "" {
        yt.notice = "That video is no longer available"
    } else if channel != "" {
        yt.notice = "That creator is no longer available"
    } else if playlist != "" {
        yt.notice = "That playlist is no longer available"
    }
    yt
}

/// Likes a comment, or takes the like back: the person's own, kept with the workspace, since
/// YouTube lets no app act as them.
action like_comment(yt: YouTube, c: Comment, liked: Bool = not yt.liked_comments.contains(c.key)) (
    icon: .heart,
    label: "Like the comment",
    did: if liked { "liked a comment" } else { "took back a comment like" },
) {
    if liked { yt.liked_comments.add(c.key) } else { yt.liked_comments.remove(c.key) }
}

/// The app's window: the person's subscriptions, trending, what they kept and what they watched,
/// with search over the service's catalogue.
fn feed_place_title(yt: YouTube, here: Text) -> Text {
    if here == "search" {
        "Search YouTube"
    } else if here == "subscriptions" {
        "Subscriptions"
    } else if here == "trending" {
        "Trending"
    } else if here == "later" {
        "Watch later"
    } else if here == "playlists" {
        "Playlists"
    } else if here == "liked" {
        "Liked videos"
    } else if here == "history" {
        "History"
    } else if here == "settings" {
        "Settings"
    } else if let ch = yt.channels.find(c -> c.key == here) { ch.name } else { "YouTube" }
}

view feed(yt: YouTube) {
    state place: Text = "subscriptions"
    let subs = subscribed_videos(yt)
    let trending = trending_videos(yt)
    let later = queue_videos(yt)
    let liked = yt.videos.filter(.liked).sort_by(.published, desc)
    let mine = my_history(yt, invoker)
    // A search shows its own place until the person chooses another: choosing a place closes the
    // search (`end_search`), so the feed they pick is the one that shows.
    let searched = yt.search_state != ""
    let here = if searched { "search" } else { place }
    ui.NavShell(content_kind: .grid, title: feed_place_title(yt, here), sidebar_title: "YouTube") {
        sidebar: {
            ui.NavList(selected: here) {
                ui.NavItem("search", "Search YouTube", icon: .search) {
                    on select: set(place, "search")
                }
                ui.NavItem("subscriptions", "Subscriptions", icon: .rss, count: subs.len()) {
                    on select: set(place, "subscriptions").then(end_search(yt))
                }
                ui.NavItem("trending", "Trending", icon: .flame, count: trending.len()) {
                    on select: set(place, "trending").then(end_search(yt))
                }
                ui.NavSection("You", collapsible: true) {
                    ui.NavItem("later", "Watch later", icon: .bookmark, count: later.len()) {
                        on select: set(place, "later").then(end_search(yt))
                    }
                    ui.NavItem("playlists", "Playlists", icon: .list, count: yt.playlists.len()) {
                        on select: set(place, "playlists").then(end_search(yt))
                    }
                    ui.NavItem("liked", "Liked videos", icon: .thumbs_up, count: liked.len()) {
                        on select: set(place, "liked").then(end_search(yt))
                    }
                    ui.NavItem("history", "History", icon: .history, count: mine.len()) {
                        on select: set(place, "history").then(end_search(yt))
                    }
                    ui.NavItem("settings", "Settings", icon: .settings) {
                        on select: set(place, "settings").then(end_search(yt))
                    }
                }
                if not yt.subscriptions.is_empty() {
                    ui.NavSection("Subscriptions", collapsible: true) {
                        for c in subscribed_channels(yt) {
                            ui.NavItem(
                                "channel/{c.key}",
                                c.name,
                                icon: .users,
                                count: yt.videos.count(v -> v.channel_key == c.key),
                            ) {
                                on select: set(place, "channel").then(end_search(yt)).then(open(c))
                            }
                        }
                    }
                }
            }
        }
        actions: {
            ui.SearchButton()
            std.header {
                // What was opened lately is the system's, as search is: the button opens the
                // shell's history narrowed to this app, and the app keeps no list of it.
                ui.Button("Recently opened", icon: .clock, icon_only: true, role: .plain) {
                    on press: session.recents(app: "so.tilo.tube")
                }
            }
        }
        content: {
            stack(
                fill,
                padding: if not yt.online or yt.trouble != "" { .group } else { .section },
                gap: .group,
            ) {
                // YouTube unreachable says so over whichever place the person stands on, in
                // the service's own words, and the way to ask again: what the workspace
                // keeps is still here to watch, queue and read.
                if yt.notice != "" {
                    ui.Banner("YouTube", message: yt.notice, kind: .info, action: "Dismiss") {
                        on act: dismiss_notice(yt)
                    }
                }
                if not yt.online or yt.trouble != "" {
                    // The notice keeps the page's gutter under it: the line that says what is
                    // still here belongs to the feed, and stands a gutter off the notice.
                    stack(gap: .group) {
                        std.service_banner(
                            "YouTube",
                            yt.online,
                            yt.trouble,
                            retry: refresh_feed(yt),
                        )
                        if not yt.online {
                            text(
                                "Your queue and history are still here.",
                                role: .caption,
                                secondary: true,
                            )
                        }
                    }
                }
                // The subscription grid scrolls its own rows within the remaining height.
                if here == "subscriptions" or here == "channel" {
                    if subs.is_empty() {
                        if yt.subscriptions.is_empty() {
                            ui.EmptyState("No subscriptions yet", icon: .rss)
                        } else {
                            ui.EmptyState("Nothing new yet", icon: .rss, action: "Refresh") {
                                on act: refresh_feed(yt)
                            }
                        }
                    } else {
                        video_grid(subs, "", fill)
                    }
                } else {
                    scroll(fill) {
                        page(full) {
                            if here == "search" {
                                search_results(yt)
                            } else if here == "history" {
                                history_list(yt, in_column: false)
                            } else if here == "later" {
                                if later.len() < yt.queue.len() {
                                    text(
                                        "{yt.queue.len() - later.len()} more queued videos will show once their details load.",
                                        role: .caption,
                                        secondary: true,
                                    )
                                }
                                if later.is_empty() {
                                    ui.EmptyState(
                                        "Nothing on the watch queue",
                                        message: "Videos you keep for later wait here, oldest first",
                                        icon: .bookmark,
                                    )
                                } else {
                                    // The queue is played from what was put on it first, and the heading
                                    // says how many wait, so a video added later is never lost out of
                                    // sight at the end of a long grid.
                                    stack(gap: .group) {
                                        if later.len() > 1 {
                                            text(
                                                "{later.len()} videos, oldest first",
                                                role: .caption,
                                            )
                                        }
                                        if let first = later.first() {
                                            row(gap: .related, align: .center) {
                                                ui.Button("Play all", icon: .play, role: .primary) {
                                                    on press: play_queue(yt).then(open(first))
                                                }
                                                ui.Button("Clear queue", icon: .trash) {
                                                    on press: clear_watch_queue(yt)
                                                }
                                            }
                                        }
                                        video_grid(later, "")
                                    }
                                }
                            } else if here == "playlists" {
                                if yt.playlists.is_empty() {
                                    ui.EmptyState(
                                        "No playlists yet",
                                        message: "Open a playlist from a channel or search results.",
                                        icon: .list,
                                    )
                                } else {
                                    ui.MediaGrid {
                                        for pl in yt.playlists.sort_by(.title) {
                                            ui.MediaCard(
                                                pl,
                                                title: pl.title,
                                                picture: pl.thumbnail,
                                                meta: [pl.channel_name, "{pl.video_count} videos"],
                                                aspect: .wide,
                                            )
                                        }
                                    }
                                }
                            } else if here == "settings" {
                                settings_page(yt)
                            } else if here == "liked" {
                                video_grid(liked, "Nothing liked yet")
                            } else if here == "trending" {
                                if trending.is_empty() {
                                    ui.EmptyState(
                                        "Nothing trending yet",
                                        icon: .flame,
                                        action: "Refresh trending",
                                    ) {
                                        on act: load_trending(yt)
                                    }
                                } else {
                                    video_grid(trending, "")
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// The videos as cards in a grid, or what the place says while it holds none. A card shows the
/// community's title and picture where the person shows them and DeArrow has them.
view video_grid(videos: List<Video>, empty: Text) {
    let yt = root YouTube
    let mine = invoker
    if videos.is_empty() {
        ui.EmptyState(empty)
    } else {
        ui.MediaGrid(size: .regular, fill) {
            for v in videos {
                ui.MediaCard(
                    v,
                    title: shown_title(yt, v, mine),
                    picture: shown_picture(yt, v, mine),
                    meta: [v.channel_name, "{views_text(v.views)} · {item_clock(v)}"],
                    aspect: .wide,
                )
            }
        }
    }
}

/// How long the video runs, as a card says it.
fn item_clock(v: Video) -> Text {
    if v.live { std.say("Live") } else { clock(v.duration) }
}

/// What the last search found: the channels, the playlists, then the videos. The field at the
/// top asks YouTube for what is typed; a query typed into the system's search reaches the same
/// place (`search_text` and `search`), so an agent or the palette finds the catalogue too.
///
/// The field starts at `search_text`, the query the results under it were found for: a search
/// run by the system's own search, or by an agent, shows the words it asked with, as every
/// search field shows what it searched for. Typing changes the field alone; Enter searches.
view search_results(yt: YouTube) {
    state typed: Text = yt.search_text
    stack(gap: .section) {
        ui.TextInput(bind: typed, placeholder: "Search YouTube", autofocus: true, fill) {
            on submit: search(yt, typed)
        }
        // The filters the search narrows to: the kinds it shows, how long its videos run and how
        // recent they are. Each is an action, so an agent narrows the search as a person does.
        row(gap: .tight, wrap: true) {
            ui.Button("All", toggled: yt.search_kind == "all") {
                on press: filter_search(yt, "all")
            }
            ui.Button("Videos", icon: .film, toggled: yt.search_kind == "video") {
                on press: filter_search(yt, "video")
            }
            ui.Button("Channels", icon: .users, toggled: yt.search_kind == "channel") {
                on press: filter_search(yt, "channel")
            }
            ui.Button("Playlists", icon: .list_video, toggled: yt.search_kind == "playlist") {
                on press: filter_search(yt, "playlist")
            }
        }
        row(gap: .tight, wrap: true, align: .center) {
            text("Length", role: .caption)
            ui.Button("Any", toggled: yt.search_length == "any") {
                on press: filter_length(yt, "any")
            }
            ui.Button("Under 4 min", toggled: yt.search_length == "short") {
                on press: filter_length(yt, "short")
            }
            ui.Button("4 to 20 min", toggled: yt.search_length == "medium") {
                on press: filter_length(yt, "medium")
            }
            ui.Button("Over 20 min", toggled: yt.search_length == "long") {
                on press: filter_length(yt, "long")
            }
        }
        row(gap: .tight, wrap: true, align: .center) {
            text("Posted", role: .caption)
            ui.Button("Any time", toggled: yt.search_published == "any") {
                on press: filter_published(yt, "any")
            }
            ui.Button("Past hour", toggled: yt.search_published == "hour") {
                on press: filter_published(yt, "hour")
            }
            ui.Button("Today", toggled: yt.search_published == "today") {
                on press: filter_published(yt, "today")
            }
            ui.Button("This week", toggled: yt.search_published == "week") {
                on press: filter_published(yt, "week")
            }
            ui.Button("This month", toggled: yt.search_published == "month") {
                on press: filter_published(yt, "month")
            }
            ui.Button("This year", toggled: yt.search_published == "year") {
                on press: filter_published(yt, "year")
            }
        }
        search_found(yt)
    }
}

/// What the search asked for, found: the state it stands in, then the channels, the playlists and
/// the videos.
view search_found(yt: YouTube) {
    if yt.search_state == "searching" {
        ui.ProgressBar(label: "Searching YouTube")
    } else if yt.search_trouble != "" {
        ui.Banner("The search failed", message: yt.search_trouble, kind: .warning)
    } else if yt.search_text == "" {
        ui.EmptyState(
            "Search YouTube",
            message: "Channels, playlists and videos, by name",
            icon: .search,
        )
    } else {
        // What the kind filter shows: choosing videos shows the videos alone, and `all` shows
        // every kind the answer brought.
        let channels: List<Channel> = if shows_kind(yt, "channel") {
            found_channels(yt)
        } else { [] }
        let playlists: List<Playlist> = if shows_kind(yt, "playlist") {
            found_playlists(yt)
        } else { [] }
        let videos: List<Video> = if shows_kind(yt, "video") { found(yt) } else { [] }
        if channels.is_empty() and playlists.is_empty() and videos.is_empty() {
            ui.EmptyState(
                "Nothing found",
                message: "Nothing matches {yt.search_text}",
                icon: .search,
            )
        } else {
            stack(gap: .section) {
                if not channels.is_empty() {
                    ui.Section("Channels") {
                        for c in channels {
                            channel_row(c)
                        }
                    }
                }
                if not playlists.is_empty() {
                    ui.Section("Playlists") {
                        ui.MediaGrid(size: .small) {
                            for p in playlists {
                                ui.MediaCard(
                                    p,
                                    title: p.title,
                                    picture: p.thumbnail,
                                    meta: [p.channel_name, "{p.video_count} videos"],
                                    aspect: .wide,
                                )
                            }
                        }
                    }
                }
                if not videos.is_empty() {
                    ui.Section("Videos") {
                        video_grid(videos, "")
                    }
                }
            }
        }
    }
}

/// How much of a video was watched, as a percentage.
fn share_text(share: Float) -> Text {
    "{share * 100.0}%"
}

/// What the person watched, newest first, with how far they got. This is the history's place in
/// the feed, and a watched video's own page: the same list, whether the person opened History or
/// the video they watched.
view watched_page(h: WatchEntry) {
    let yt = root YouTube
    let entries = my_history(yt, invoker)
    ui.NavShell(content_kind: .list, title: "History", count: entries.len()) {
        actions: {
            std.header {
                button(delete_history(yt)) as clear
            }
        }
        content: {
            history_list(yt, in_column: true, fill)
        }
    }
}

/// The history in the feed's content: the same rows as its own place draws. The feed scrolls its
/// page, so the list stands as tall as its rows there; its own place gives it the column.
view history_list(yt: YouTube, in_column: Bool) {
    let entries = my_history(yt, invoker)
    if entries.is_empty() {
        ui.EmptyState("Nothing watched yet", icon: .history)
    } else {
        std.list(entries, in_column: in_column) { (entry, at) ->
            ui.ListItem(item: entry, presence: at) {
                row(gap: .tight, align: .center) {
                    watch_row(entry)
                    ui.Button("Play again", icon: .play, icon_only: true, role: .plain) {
                        on press: play_again(yt, entry)
                    }
                }
            }
        }
    }
}

/// Plays the video a history entry names, from where the person left off.
action play_again(yt: YouTube, h: WatchEntry) uses time {
    if let v = yt.videos.find(x -> x.key == h.key) {
        let left = left_at(h, v)
        progress(v, left)
        play_items(yt, [v], v.key)
        let p = session(yt)
        playback.remember_position(p, left * p.length, now)
    }
}

/// A channel's page: its banner, its avatar and name, whether the person follows it, and its
/// videos, newest first.
view channel_page(c: Channel) {
    let yt = root YouTube
    let videos = yt.videos.filter(v -> v.channel_key == c.key).sort_by(.published, desc)
    std.page(c, canvas: true) {
        header: {
            if subscribed(yt, c) {
                ui.Button("Unsubscribe", icon: .check) {
                    on press: toggle_subscription(c)
                }
            } else {
                ui.Button("Subscribe", icon: .bell, role: .primary) {
                    on press: toggle_subscription(c)
                }
            }
            ui.Button("Refresh", icon: .refresh, icon_only: true) {
                on press: refresh_channel(c)
            }
        }
        if c.banner != "" {
            ui.Image(c.banner, alt: "{c.name}'s banner", fit: .cover, aspect: 4.0)
        }
        row(gap: .section, align: .center) {
            if c.avatar != "" {
                ui.Image(c.avatar, alt: c.name, fit: .cover, aspect: 1.0, min: 4rem, max: 4rem)
            } else {
                ui.Avatar(name: c.name)
            }
            stack(gap: .tight) {
                row(gap: .tight, align: .center) {
                    text(c.name, role: .large_title)
                    if c.verified {
                        ui.Icon(.circle_check, tone: .info)
                    }
                }
                ui.Facts {
                    ui.Fact(c.handle)
                    ui.Fact(subscribers_text(c.subscribers))
                    ui.Fact("{videos.len()} videos")
                }
            }
        }
        if c.description != "" {
            ui.Section("About") {
                text(c.description)
            }
        }
        ui.Section("Videos") {
            video_grid(videos, "No videos here yet")
        }
    }
}

/// A video's page: it plays at the top, then its name, who made it, what people did with it, what
/// it says, and what YouTube plays next.
view video_page(v: Video) {
    // Why the player could not show the video, in its own words; empty while it plays or waits.
    state failed: Text = ""
    // Where in the video the player stopped: the notice names the place, and Try again continues
    // from it.
    state stopped_at: Float = 0.0
    // How fast the player here plays, and the captions it shows: the window's own choices, which
    // the player's gear menu sets and which outlast this page on this window. A rate of nought
    // means the member has not changed it here yet, so their own speed applies.
    state rate: Float = 0.0
    state caption_language: Text = ""
    // The comment the person is answering, when they are, and what they typed: the reply goes to
    // the workspace, so the composer stays beside the comment until it is sent.
    state reply_to: Option<Text> = .none
    state reply_text: Text = ""
    // Active details drawer tab: 0 = Description, 1 = Chapters, 2 = Comments, 3 = Up next.
    state drawer_tab: Int = 0
    let yt = root YouTube
    let mine = invoker
    let p = yt.playing
    let stopped = clock(stopped_at.max(0.0).to_int())
    let held = if let playing = p { playing.track == v.key } else { false }
    let channel = yt.channels.find(c -> c.key == v.channel_key)
    let left = if let h = watched_before(yt, mine, v) { left_at(h, v) } else { 0.0 }
    let speed = if rate > 0.0 { rate } else { prefs_for(yt, mine)?.speed ?? 1.0 }
    let player_mode = prefs_for(yt, mine)?.player_mode ?? "standard"
    let shows_comments = prefs_for(yt, mine)?.comments ?? true
    let chapters = description_chapters(v.description)
    let current_at = if let playing = p { if held { playing.at } else { left } } else { left }
    let active_chap = active_chapter_second(chapters, current_at)
    let player_aspect = if player_mode == "theatre" {
        21.0 / 9.0
    } else if player_mode == "mini" { 3.2 } else { 16.0 / 9.0 }
    std.page(v, canvas: true) {
        header: {
            button(like(v)) as like
            button(watch_later(v)) as later
            button(copy_link(v)) as copy_link
        }
        layers(fill, aspect: player_aspect) {
            if v.stream == "" {
                let poster = shown_picture(yt, v, invoker)
                if poster != "" {
                    ui.Image(poster, alt: shown_title(yt, v, invoker), fit: .cover, fill)
                }
                // Play stands centred over the poster, not stretched across the box: the layer
                // that fills the cell is the picture, and a control keeps its own size.
                row(fill, align: .center, distribute: .center) {
                    ui.Button("Play", icon: .play, role: .primary) {
                        on press: resume(v)
                    }
                }
            } else if held {
                // Where the person chose to see a kind of segment rather than have it skipped,
                // the button stands over the picture and nothing moves until they press it.
                if let playing = p {
                    // The card keeps where it stands in seconds; a segment is found by the share
                    // of the video it covers.
                    let share = if v.duration > 0 {
                        playing.at / v.duration.to_float()
                    } else { 0.0 }
                    if let segment = segment_offered(yt, v, share, mine) {
                        stack(at: .bottom_trailing, padding: .related) {
                            ui.Button("Skip {kind_name(segment.category)}", icon: .skip_forward) {
                                on press: skip_marked(v, share)
                            }
                        }
                    }
                }
                // The session is playing this video: the player is the session's own, so the
                // live card, the media keys and another device move the same playhead.
                if let playing = p {
                    ui.VideoPlayer(
                        title: shown_title(yt, v, mine),
                        poster: shown_picture(yt, v, mine),
                        source: v.stream,
                        playing: playing.state == .playing,
                        position: playing.at,
                        duration: v.duration.to_float(),
                        rate: speed,
                        caption_tracks: caption_tracks_of(yt, v),
                        caption_notice: captions_named(yt, v, caption_language),
                        captions: captions_of(yt, v, caption_language),
                        caption_language: caption_language,
                        markers: segment_marks(yt, v, mine),
                        qualities: ["auto", "1080p", "720p", "480p"],
                        playing_quality: quality_of(yt, mine),
                        live: v.live,
                        fill,
                    ) {
                        on set_playing(now_playing: Bool): playback.set_playing(
                            playing,
                            now_playing,
                        )
                        // The playhead moved where a segment SponsorBlock marks is: the same skip
                        // as when playback reaches one on its own.
                        on seek(place: Float): playback
                            .seek(playing, place)
                            .then(skip_segment(v, place))
                        // The player reports where it got to every five seconds and once when it
                        // stops, so a video watched without touching the playhead is remembered
                        // where it was left. A report that lands in a segment SponsorBlock marks
                        // moves the playhead past it, so a sponsor read is not watched.
                        on progress(share: Float): playback
                            .set_share(playing, share)
                            .then(progress(v, share))
                            .then(skip_segment(v, share))
                            .then(autoplay_next(yt, playing, share))
                        on length(seconds: Float): playback.set_length(playing, seconds)
                        // The speed the person chose is kept with their preferences, so the
                        // next video and their other devices play at it too.
                        on set_rate(chosen: Float): set(rate, chosen).then(set_speed(yt, chosen))
                        // The track is the window's choice; one the service has not written yet
                        // asks for its words, so the player draws them when they come.
                        on select_captions(language: Text): set(caption_language, language)
                            .then(choose_captions(v, language))
                        on select_quality(quality: Text): play_at_quality(v, quality)
                        on fail(reason: Text, at: Float): set(failed, reason)
                            .then(set(stopped_at, at))
                    }
                }
            } else {
                let poster = shown_picture(yt, v, mine)
                if poster != "" {
                    ui.Image(poster, alt: shown_title(yt, v, mine), fit: .cover, fill)
                }
                row(fill, align: .center, distribute: .center) {
                    ui.Button("Play", icon: .play, role: .primary) {
                        on press: play(v)
                    }
                }
            }
        }
        // Quick playback controls bar: layout mode (Standard / Theatre / Mini), speed, quality,
        // captions, and resume from last watched position.
        row(gap: .related, align: .center, wrap: true) {
            if space.compact {
                ui.MenuButton(
                    if player_mode == "theatre" {
                        "Theatre"
                    } else if player_mode == "mini" { "Mini" } else { "Standard" },
                    icon: .maximize,
                    size: .small,
                ) {
                    ui.MenuItem("Standard", checked: player_mode_index(player_mode) == 0) {
                        on choose: set_player_mode_index(yt, 0)
                    }
                    ui.MenuItem("Theatre", checked: player_mode_index(player_mode) == 1) {
                        on choose: set_player_mode_index(yt, 1)
                    }
                    ui.MenuItem("Mini", checked: player_mode_index(player_mode) == 2) {
                        on choose: set_player_mode_index(yt, 2)
                    }
                }
            } else {
                ui.ToggleGroup(selected: player_mode_index(player_mode), label: "Player layout") {
                    ui.Segment("Standard")
                    ui.Segment("Theatre")
                    ui.Segment("Mini")
                    on change(i): set_player_mode_index(yt, i)
                }
            }
            ui.MenuButton("Speed {speed}×", icon: .gauge, size: .small) {
                ui.MenuItem("0.5×", checked: speed == 0.5) {
                    on choose: set(rate, 0.5).then(set_speed(yt, 0.5))
                }
                ui.MenuItem("0.75×", checked: speed == 0.75) {
                    on choose: set(rate, 0.75).then(set_speed(yt, 0.75))
                }
                ui.MenuItem("1×", checked: speed == 1.0) {
                    on choose: set(rate, 1.0).then(set_speed(yt, 1.0))
                }
                ui.MenuItem("1.25×", checked: speed == 1.25) {
                    on choose: set(rate, 1.25).then(set_speed(yt, 1.25))
                }
                ui.MenuItem("1.5×", checked: speed == 1.5) {
                    on choose: set(rate, 1.5).then(set_speed(yt, 1.5))
                }
                ui.MenuItem("1.75×", checked: speed == 1.75) {
                    on choose: set(rate, 1.75).then(set_speed(yt, 1.75))
                }
                ui.MenuItem("2×", checked: speed == 2.0) {
                    on choose: set(rate, 2.0).then(set_speed(yt, 2.0))
                }
            }
            ui.MenuButton("Quality: {quality_of(yt, mine)}", icon: .settings, size: .small) {
                ui.MenuItem("auto", checked: quality_of(yt, mine) == "auto") {
                    on choose: play_at_quality(v, "auto")
                }
                ui.MenuItem("1080p", checked: quality_of(yt, mine) == "1080p") {
                    on choose: play_at_quality(v, "1080p")
                }
                ui.MenuItem("720p", checked: quality_of(yt, mine) == "720p") {
                    on choose: play_at_quality(v, "720p")
                }
                ui.MenuItem("480p", checked: quality_of(yt, mine) == "480p") {
                    on choose: play_at_quality(v, "480p")
                }
            }
            ui.MenuButton(
                if caption_language == "" {
                    "Captions: Off"
                } else { "Captions: {caption_language}" },
                icon: .captions,
                size: .small,
            ) {
                ui.MenuItem("Off", checked: caption_language == "") {
                    on choose: set(caption_language, "").then(choose_captions(v, ""))
                }
                for cap in yt.captions.filter(c -> c.video_key == v.key) {
                    ui.MenuItem(cap.label, checked: caption_language == cap.language) {
                        on choose: set(caption_language, cap.language)
                            .then(choose_captions(v, cap.language))
                    }
                }
            }
            let left_sec = left * v.duration.to_float()
            if left_sec >= 1.0 and not held {
                ui.Button(
                    "Resume from {clock(left_sec.to_int())}",
                    icon: .play,
                    size: .small,
                    role: .primary,
                ) {
                    on press: resume(v)
                }
            }
        }
        // Interactive chapters scrubber strip when the video has timestamped chapters.
        if not chapters.is_empty() {
            row(gap: .tight, align: .center, wrap: true) {
                for ch in chapters.take(12) {
                    let sec = chapter_seconds(ch)
                    ui.Button(
                        "{clock(sec.to_int())} {chapter_title(ch)}",
                        size: .small,
                        toggled: sec == active_chap,
                    ) {
                        on press: seek_chapter(v, sec)
                    }
                }
            }
        }
        // The player could not show the video: where it stopped and what the engine said, and one
        // press to ask the service for the address again and play on from that place.
        if failed != "" {
            ui.Banner(
                if stopped_at > 0.0 {
                    "The stream stopped at {stopped}"
                } else { "This video won't play here" },
                message: failed,
                kind: .warning,
                action: "Try again",
            ) {
                on act: set(failed, "").then(retry_playback(v, stopped_at))
            }
        }
        // What the video is: its name, who made it and what people did with it, under the
        // player. The page scrolls as a whole (std.page's own scroll), so this is a plain
        // column: a `scroll` of its own would have no height to fill in a page that grows with
        // what it holds.
        stack(gap: .related) {
            text(shown_title(yt, v, invoker), role: .title)
            row(gap: .related, align: .center, wrap: true) {
                if let c = channel {
                    ui.Avatar(name: c.name)
                    ui.Button(c.name, icon: .users) {
                        on press: open(c)
                    }
                    ui.Button(
                        if subscribed(yt, c) { "Unsubscribe" } else { "Subscribe" },
                        icon: if subscribed(yt, c) { .check } else { .bell },
                    ) {
                        on press: toggle_subscription(c)
                    }
                } else {
                    ui.Avatar(name: v.channel_name)
                    text(v.channel_name, role: .subheading)
                }
                spacer()
                ui.Button(
                    if v.liked { "Liked" } else { "Like" },
                    icon: .thumbs_up,
                    toggled: v.liked,
                    count: v.likes,
                ) {
                    on press: like(v)
                }
                ui.Button(
                    "Watch later",
                    icon: .bookmark,
                    toggled: queued(yt, v.key),
                    icon_only: false,
                ) {
                    on press: watch_later(v)
                }
            }
        }
        stack(gap: .group) {
            ui.Facts {
                ui.Fact(views_text(v.views), icon: .eye)
                ui.Fact(v.published, icon: .calendar)
                if v.live {
                    ui.Fact("Live", icon: .rss)
                }
                if v.dislikes > 0 and (prefs_for(yt, invoker)?.dislikes ?? true) {
                    ui.Fact("{count_text(v.dislikes)}", icon: .thumbs_down)
                }
                ui.Fact(clock(v.duration), icon: .clock)
            }
            ui.ToggleGroup(selected: drawer_tab, label: "Video details") {
                ui.Segment("All")
                ui.Segment("Description")
                ui.Segment("Chapters ({chapters.len()})")
                ui.Segment("Comments ({comments_of(yt, v.key).len()})")
                ui.Segment("Up next")
                on change(i): set(drawer_tab, i)
            }
            if drawer_tab == 0 or drawer_tab == 1 {
                ui.Section("Description") {
                    text(v.description, role: .reading)
                }
            }
            if drawer_tab == 2 or drawer_tab == 0 and not chapters.is_empty() {
                ui.Section("Chapters") {
                    if chapters.is_empty() {
                        text(
                            "No chapters in this video's description.",
                            role: .caption,
                            secondary: true,
                        )
                    } else {
                        for ch in chapters {
                            let sec = chapter_seconds(ch)
                            ui.ListRow(
                                title: chapter_title(ch),
                                secondary: clock(sec.to_int()),
                                icon: if sec == active_chap { .play } else { .bookmark },
                                selected: sec == active_chap,
                            ) {
                                on activate: seek_chapter(v, sec)
                            }
                        }
                    }
                }
            }
            if drawer_tab == 4 or drawer_tab == 0 and not plays_next(yt, v).is_empty() {
                ui.Section("Up next") {
                    ui.Toggle(shown: prefs_for(yt, invoker)?.autoplay ?? false, label: "Autoplay") {
                        on check(on): set_autoplay(yt, on)
                    }
                    if plays_next(yt, v).is_empty() {
                        text("No upcoming videos queued.", role: .caption, secondary: true)
                    } else {
                        ui.MediaGrid(size: .small) {
                            for next in plays_next(yt, v).take(8) {
                                ui.MediaCard(
                                    next,
                                    title: shown_title(yt, next, invoker),
                                    picture: shown_picture(yt, next, invoker),
                                    meta: [next.channel_name, views_text(next.views)],
                                    aspect: .wide,
                                )
                            }
                        }
                    }
                }
            }
            if drawer_tab == 0 or drawer_tab == 3 {
                if shows_comments {
                    comments_section(yt, v, reply_to, reply_text)
                } else {
                    text("Comments are turned off in Settings.", role: .caption, secondary: true)
                }
            }
            if v.found_for != "" {
                ui.Chip("Found for {v.found_for}", icon: .search)
            }
        }
    }
}

/// A video's comments, most liked first, with the replies members wrote and the one the person is
/// answering: read them, reply to one, take back a reply of their own.
view comments_section(
    yt: YouTube,
    v: Video,
    reply_to: State<Option<Text>>,
    reply_text: State<Text>,
) {
    let comments = comments_of(yt, v.key)
    if comments.is_empty() {
        ui.EmptyState("No comments yet", icon: .message_square, action: "Refresh comments") {
            on act: refresh_comments(v)
        }
    } else {
        ui.Section("Comments") {
            stack(gap: .related) {
                for c in comments {
                    stack(gap: .tight) {
                        row(gap: .tight, align: .center) {
                            ui.Avatar(name: c.author)
                            text(c.author, role: .label)
                            if c.pinned {
                                ui.Chip("Pinned", icon: .pin)
                            }
                            if c.hearted {
                                ui.Chip("Liked by the creator", icon: .heart)
                            }
                            spacer()
                            if c.likes > 0 {
                                text(count_text(c.likes), role: .caption)
                            }
                            ui.Button(
                                "",
                                icon: .heart,
                                icon_only: true,
                                toggled: yt.liked_comments.contains(c.key),
                                accessible_name: std.say("Like the comment"),
                            ) {
                                on press: like_comment(yt, c)
                            }
                            ui.Button("Reply", icon: .reply, icon_only: true) {
                                on press: set(reply_to, c.key).then(set(reply_text, ""))
                            }
                        }
                        text(c.text, role: .reading)
                        // The workspace's replies under the comment: the person's own, and the
                        // ones carried from before the app recorded members.
                        for r in replies_to(yt, c.key) {
                            row(gap: .tight, align: .center) {
                                text(r.text, role: .caption)
                                spacer()
                                if r.member == .some(invoker) or r.member == .none {
                                    ui.Button(
                                        "Delete",
                                        icon: .trash,
                                        icon_only: true,
                                        role: .destructive,
                                    ) {
                                        on press: retract_reply(r)
                                    }
                                }
                            }
                        }
                        if let answering = reply_to {
                            if answering == c.key {
                                row(gap: .tight, align: .end) {
                                    ui.TextInput(bind: reply_text, placeholder: "Reply", fill)
                                    ui.Button("Send", icon: .send, role: .primary) {
                                        on press: reply_to_comment(c, reply_text)
                                            .then(
                                                set(reply_to, .none),
                                            )
                                    }
                                    ui.Button("Cancel") {
                                        on press: set(reply_to, .none)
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

/// A playlist's page: what it holds, in the order its maker put it in, and the way to play it
/// from the first.
view playlist_page(p: Playlist) {
    let yt = root YouTube
    let videos = playlist_videos(yt, p)
    std.page(p, canvas: true) {
        header: {
            ui.Button("Refresh", icon: .refresh, icon_only: true) {
                on press: refresh_playlist(p)
            }
        }
        row(gap: .section, align: .center) {
            if p.thumbnail != "" {
                ui.Image(p.thumbnail, alt: p.title, fit: .cover, aspect: 16.0 / 9.0, max: 20rem)
            }
            stack(gap: .tight) {
                text(p.title, role: .title)
                text(p.channel_name, role: .caption)
                text("{p.video_count} videos", role: .caption)
                if let first = videos.first() {
                    row(gap: .tight) {
                        ui.Button("Play all", icon: .play, role: .primary) {
                            on press: play_playlist(p).then(open(first))
                        }
                    }
                }
            }
        }
        if videos.is_empty() {
            // Opening the page asks the service what the playlist holds; until it answers, the
            // page says it is coming rather than that it shows nothing.
            if p.video_count > 0 {
                ui.ProgressBar(label: "Loading the playlist")
            } else {
                ui.EmptyState(
                    "Nothing shown from this playlist yet",
                    message: "Its videos appear once YouTube says what it holds",
                    icon: .list_video,
                )
            }
        } else {
            video_grid(videos, "")
        }
    }
}

/// How this member likes to watch: what follows them to every device. Every switch and choice is
/// an action, so an agent sets one as a person does, and the same record is what the watch page
/// reads.
view settings_page(yt: YouTube) {
    state invite: Text = ""
    let mine = invoker
    let prefs = prefs_for(yt, mine)
    let speed = prefs?.speed ?? 1.0
    let quality = quality_of(yt, mine)
    stack(gap: .section) {
        ui.Section("Playback") {
            ui.Toggle(shown: prefs?.autoplay ?? false, label: "Play the next video on its own") {
                on check(on): set_autoplay(yt, on)
            }
            ui.Toggle(shown: prefs?.comments ?? true, label: "Show comments") {
                on check(on): set_comments(yt, on)
            }
            ui.Toggle(shown: prefs?.dislikes ?? true, label: "Show dislike counts") {
                on check(on): set_dislikes(yt, on)
            }
            row(gap: .tight, align: .center, wrap: true) {
                text("Speed", role: .caption)
                for choice in [0.5, 0.75, 1.0, 1.25, 1.5, 2.0] {
                    ui.Button("{choice}×", toggled: speed == choice) {
                        on press: set_speed(yt, choice)
                    }
                }
            }
            row(gap: .tight, align: .center, wrap: true) {
                text("Preferred quality", role: .caption)
                for choice in ["auto", "1080p", "720p", "480p"] {
                    ui.Button(
                        if choice == "auto" { "Automatic" } else { choice },
                        toggled: quality == choice,
                    ) {
                        on press: set_quality(yt, choice)
                    }
                }
            }
        }
        ui.Section("Community marks") {
            ui.Toggle(
                shown: prefs?.sponsorblock ?? true,
                label: "Skip segments SponsorBlock marks",
            ) {
                on check(on): set_sponsorblock(yt, on)
            }
            // Each kind the community marks is handled on its own: skipped, marked with a Skip
            // button, or ignored.
            for kind in segment_kinds() {
                stack(gap: .tight) {
                    row(gap: .tight, align: .center, wrap: true) {
                        text(kind_name(kind), role: .label, fill: 1.0)
                        for mode in ["skip", "show", "disabled"] {
                            ui.Button(mode_name(mode), toggled: kind_mode(prefs, kind) == mode) {
                                on press: set_segment_mode(yt, kind, mode)
                            }
                        }
                    }
                    text(kind_blurb(kind), role: .caption, secondary: true)
                }
            }
            ui.Toggle(
                shown: prefs?.dearrow ?? true,
                label: "Community titles and pictures (DeArrow)",
            ) {
                on check(on): set_dearrow(yt, on)
            }
            if prefs?.dearrow ?? true {
                ui.Toggle(shown: prefs?.dearrow_titles ?? true, label: "Replace titles") {
                    on check(on): set_dearrow_titles(yt, on)
                }
                ui.Toggle(shown: prefs?.dearrow_thumbnails ?? true, label: "Replace pictures") {
                    on check(on): set_dearrow_thumbnails(yt, on)
                }
            }
            text(
                "Segments are marked by the SponsorBlock community, in their colour on the seek bar.",
                role: .caption,
                secondary: true,
            )
            text(
                "Dislike counts come from Return YouTube Dislike, as its users voted.",
                role: .caption,
                secondary: true,
            )
        }
        ui.Section("Grayjay sync") {
            let approved = yt.devices.filter(d -> d.approved and not d.revoked)
            let waiting = yt.devices.filter(d -> not d.approved and not d.revoked)
            row(gap: .related, align: .center, wrap: true) {
                text(grayjay_summary(yt), role: .caption, secondary: true)
                if not approved.is_empty() {
                    ui.Button("Sync now", icon: .refresh) {
                        on press: sync_devices(yt)
                    }
                }
            }
            text("Pair a device", role: .caption)
            text(
                "In Grayjay, open Sync and choose Add device, then paste its invite here.",
                role: .caption,
                secondary: true,
            )
            row(gap: .tight) {
                ui.TextInput(bind: invite, placeholder: "Invite from Grayjay", fill) {
                    on submit: pair_device(yt, invite).then(set(invite, ""))
                }
                ui.Button("Pair device", icon: .link) {
                    on press: pair_device(yt, invite).then(set(invite, ""))
                }
            }
            if not waiting.is_empty() {
                text("Waiting for your approval", role: .caption)
                for d in waiting {
                    ui.ListRow(
                        title: d.name,
                        secondary: "Approve it if Grayjay shows the fingerprint {d.key}",
                        icon: .shield,
                    ) {
                        trailing: {
                            ui.Button("Approve device", icon: .check, size: .small) {
                                on press: approve_device(yt, d)
                            }
                        }
                    }
                }
            }
            text("Approved devices", role: .caption)
            if approved.is_empty() {
                text(
                    "No approved devices yet. Pairing needs a confirmation on both ends.",
                    role: .caption,
                    secondary: true,
                )
            }
            for d in approved {
                ui.ListRow(
                    title: d.name,
                    secondary: grayjay_device_note(d),
                    meta: if d.last_error != "" { "Needs attention" } else { "Ready" },
                    meta_tone: if d.last_error != "" { .danger } else { .success },
                    icon: .monitor,
                ) {
                    trailing: {
                        ui.Button(
                            "Revoke device",
                            icon: .trash,
                            icon_only: true,
                            size: .small,
                            role: .destructive,
                        ) {
                            on press: revoke_device(yt, d)
                        }
                    }
                }
            }
        }
    }
}

/// A video in a list: its name, who made it and how many people watched it.
view video_row(v: Video) {
    row(
        v.title,
        secondary: v.channel_name,
        meta: v.published,
        mark: if queued(root YouTube, v.key) { .bookmark } else if v.liked { .thumbs_up },
    )
}

/// A channel in a list: its name, its handle and how many people follow it.
view channel_row(c: Channel) {
    ui.ListRow(title: c.name, secondary: c.handle, value: subscribers_text(c.subscribers)) {
        avatar: {
            ui.Avatar(name: c.name)
        }
        on activate: open(c)
    }
}

/// A video in the history: its name, who made it and when the person watched it.
view watch_row(h: WatchEntry) {
    row(
        h.title,
        secondary: h.channel_name,
        value: if h.progress > 0.0 { "{share_text(h.progress)}" } else { "" },
        meta: h.watched,
    )
}
