app so.tilo.video-editor "Video Editor" (
    icon: .film,
    category: .multimedia,
    tagline: "Cuts video and sound into a film",
    keywords: ["video editor", "video", "film", "timeline", "cut", "trim", "split", "transition", "title", "export", "videobearbeitung", "video schneiden", "film", "zeitleiste", "schnitt", "exportieren", "kdenlive", "imovie", "pitivi", "clipchamp", "edit video", "videoschnitt", "filmschnitt", "schneiden", "film bearbeiten", "video bearbeiten", "videos schneiden", "rendern", "zusammenschneiden"],
    document: editor.projects,
)

use so.tilo.playback as playback

op "probe"
op "still"
op "waveform"
op "render"
op "mix"
op "sample"
op "thumb"
op "play"
op "cut"
op "scrub"

/// What a source is: a picture that moves, a sound, a still, words, or a geometric shape.
enum Form {
    video
    audio
    image
    title
    shape
}

/// How a title's lines sit in its box.
enum Align {
    left
    centre
    right
}

/// One source in the bin: what it is, where its bytes are, and, for a title, the words it
/// draws.
///
/// A clip references its source; the bytes stay where the file was chosen from, so another
/// member resolves them on their own device.
type Media (title: name, untitled: "Untitled source") {
    name: Text
    form: Form = .video
    duration: Float = 0.0
    width: Int = 0
    height: Int = 0
    fps: Float = 0.0
    /// Its place in the palette, which tints its bin swatch and its clips.
    palette: Int = 0
    /// The address its bytes read at (`tilo-blob://…`); empty for a title.
    path: Text = ""
    has_audio: Bool = false
    /// Its picture as the bin shows it, kept once the engine drew it.
    still: Text = ""
    /// Its loudness across the whole file, a fraction of full scale, as the waveform draws it.
    peaks: List<Float>
    /// Whether this device cannot read the source's bytes: they were never brought here, or they
    /// live on another device of the workspace. Its clips draw nothing until it is relinked.
    missing: Bool = false
    /// A title's words.
    words: Text = ""
    /// A title's cap height, a fraction of the frame height.
    size: Float = 0.12
    red: Float = 1.0
    green: Float = 1.0
    blue: Float = 1.0
    alpha: Float = 1.0
    align: Align = .centre
    bold: Bool = true
    italic: Bool = false
    /// A title's backing plate, 0 for none.
    backdrop: Float = 0.0
    /// The family a title's words are set in; empty for the system's own sans.
    font: Text = ""
    /// Explicit font weight (400 regular, 500 medium, 600 semibold, 700 bold; 0 falls back to bold).
    weight: Int = 0
    /// Letter-spacing in em.
    tracking: Float = 0.0
    /// Line-height multiplier.
    line_height: Float = 1.25
    /// Padding around a title's backing plate (fraction of frame height).
    plate_padding: Float = 0.0
    /// Corner radius of a title's backing plate or a geometric shape.
    plate_radius: Float = 0.012
    /// Geometric shape kind (`rect`, `circle`, `triangle`, `pill`, `bar`, `ring`).
    shape_kind: Text = "rect"
    /// Shape stroke width (fraction of frame height).
    stroke_width: Float = 0.0
    /// Optional WebGPU Shading Language source for a custom generator or overlay.
    shader_wgsl: Text = ""

    search {
        sort name a_z
    }
}

/// One stackable picture effect on a clip: what it is and how strong.
type Effect (title: form, untitled: "Effect") {
    form: Text
    amount: Float = 1.0
}

/// A row of the timeline. Video tracks stack above audio tracks.
type Track (title: name, untitled: "Track") {
    name: Text
    form: Form = .video
    index: Int = 1
    muted: Bool = false
    solo: Bool = false
    locked: Bool = false
    /// The fader, in decibels, 0 at unity.
    gain_db: Float = 0.0
    /// Where it sits across the stereo field: -1 hard left, 0 centre, 1 hard right.
    pan: Float = 0.0
    /// 3-band EQ preset: `flat`, `voice`, `music_bed` or `broadcast`.
    eq_preset: Text = "flat"
    /// Auto-duck this track when dialogue/other audio tracks are active.
    ducking: Bool = false
}

/// One value a clip holds at a moment of its own, and how the curve leaves it.
type Key (title: param, untitled: "Key") {
    /// The field it drives, as the engine names it (`opacity`, `pos_x`, `effect:…`).
    param: Text
    /// Seconds from the clip's start, so a move or a split carries it.
    t: Float
    v: Float
    /// `linear`, `hold` or `ease`.
    interp: Text = "linear"
}

/// One placement of a source on a track: where it starts, which part of the source it shows,
/// and how it looks and sounds.
type Clip (title: name, untitled: "Clip") {
    name: Text
    track: Track
    media: Media
    /// Its left edge on the timeline, in seconds.
    start: Float = 0.0
    /// The source in-point, in seconds into the source.
    in_point: Float = 0.0
    /// The source out-point, in seconds into the source.
    out_point: Float = 0.0
    opacity: Float = 1.0
    volume: Float = 1.0
    pan: Float = 0.0
    /// The incoming transition: empty for a hard cut, else `dissolve`, `fade`, `dip`, `dip_white`, `wipe`, `wipe_right`, `wipe_up`, `wipe_down`, `slide_left`, `slide_right`, or `zoom`.
    transition: Text = ""
    /// How long that transition runs, in seconds; 0 for its default.
    transition_duration: Float = 0.0
    fade_in: Float = 0.0
    fade_out: Float = 0.0
    palette: Int = 0
    /// The playback rate; 1 is normal.
    speed_rate: Float = 1.0
    reverse: Bool = false
    brightness: Float = 0.5
    contrast: Float = 0.5
    saturation: Float = 0.5
    exposure: Float = 0.5
    temperature: Float = 0.5
    tint: Float = 0.5
    highlights: Float = 0.5
    shadows: Float = 0.5
    vignette: Float = 0.0
    scale_x: Float = 1.0
    scale_y: Float = 1.0
    pos_x: Float = 0.0
    pos_y: Float = 0.0
    rotation: Float = 0.0
    /// The point of the picture that scaling and turning go around and that a position moves,
    /// as a fraction of it: 0.5, 0.5 is its middle, 0.0, 0.0 its top-left corner.
    anchor_x: Float = 0.5
    anchor_y: Float = 0.5
    crop_left: Float = 0.0
    crop_right: Float = 0.0
    crop_top: Float = 0.0
    crop_bottom: Float = 0.0
    corner_radius: Float = 0.0
    shadow_opacity: Float = 0.0
    border_width: Float = 0.0
    effects: Collection<Effect>
    key_enabled: Bool = false
    key_tolerance: Float = 0.22
    key_softness: Float = 0.1
    key_spill: Float = 0.5
    /// Where a value of this clip changes over its own length: a curve on a field keeps the
    /// constant field's value where no key sits near.
    keys: Collection<Key>
    /// Frames of this clip as the inspector's filmstrip shows them, and the span they were drawn
    /// for, so a trim draws them again.
    strips: List<Text>
    strips_key: Text = ""
    /// The colour the key removes, in 0..1 RGB: what a sample from the frame sets.
    key_red: Float = 0.06
    key_green: Float = 0.72
    key_blue: Float = 0.2
    /// A mask that limits where the layer shows: empty for none, else `rect` or `ellipse`.
    mask_shape: Text = ""
    mask_x: Float = 0.0
    mask_y: Float = 0.0
    mask_w: Float = 0.6
    mask_h: Float = 0.6
    mask_rotation: Float = 0.0
    mask_feather: Float = 0.12
    mask_invert: Bool = false
    /// One channel's tone curve, applied after the three grade axes: the x and y of each
    /// point, each 0..1, in ascending x. Empty is the straight line, and both ends always stay
    /// so the ends of the curve are defined.
    curve_master: List<Float>
    curve_red: List<Float>
    curve_green: List<Float>
    curve_blue: List<Float>
    /// How much of the curve is mixed in: 0 bypasses it, 1 is the curve as drawn.
    curve_mix: Float = 1.0
    /// The link group this clip is one half of: its picture and its sound move together.
    link: Text = ""
    link_follows: Bool = true
    /// True when this picture's own sound was split off onto an audio clip.
    sound_split: Bool = false
}

/// A point on the timeline a person marked.
type Marker (title: name, untitled: "Marker") {
    name: Text
    /// Seconds on the timeline.
    t: Float = 0.0
    palette: Int = 3
    note: Text = ""
}

/// A cut: its shape, its sources, its tracks and clips, and what the engine last drew of it.
type Project (title: name, untitled: "Untitled project") {
    name: Text
    fps: Float = 30.0
    width: Int = 1920
    height: Int = 1080
    /// Whether the shape was chosen by a person rather than taken from the first source.
    explicit_format: Bool = false
    /// Where a render starts and ends on the timeline; negative for the head and the end.
    mark_in: Float = -1.0
    mark_out: Float = -1.0
    /// The container an export writes.
    format: Text = "mp4"
    media: Collection<Media>
    tracks: Collection<Track>
    clips: Collection<Clip>
    markers: Collection<Marker>
    /// The frame the preview shows at `still_at`, drawn by the engine.
    still: Text = ""
    still_at: Float = -1.0
    /// The live play running in the window, by its engine stream: the device composites the cut
    /// as it plays, and the window shows each frame by `tilo-live://{live}`.
    live: Text = ""
    /// How fast that play runs: 1 at normal speed, more to shuttle, negative backwards.
    live_rate: Float = 0.0
    /// The render this cut has running, and how far it has got.
    job: Text = ""
    job_done: Int = 0
    job_total: Int = 0
    /// The finished file an export made.
    exported: Text = ""
    /// Why the last thing the engine was asked failed.
    trouble: Text = ""
    /// How far over full scale this window measured the mix, in decibels; 0 when it has not
    /// gone over. A reading of this device, kept with the cut the window shows rather than in
    /// the project file, so another member's device measures its own.
    over_db: Float = 0.0
    /// The timeline seconds where the mix it measured went over full scale.
    clips_at: List<Float>
    /// The tracks that were over on their own: what a person looks at first, since the mix is
    /// the sum of all of them.
    hot_tracks: List<Text>
    /// Master bus fader in decibels, 0 at unity.
    master_gain_db: Float = 0.0
    /// Soft-knee master bus limiter preventing harsh digital clipping.
    master_limiter: Bool = true
}

/// The workspace's cuts, and the one the window has open.
type Editor {
    projects: Collection<Project>
    open: Option<Project>
    /// The session the window plays through, so its sound has a device to meter.
    sessions: Collection<playback.Playback>
    playing: Option<playback.Playback>
}

root editor: Editor

default view window for Editor

default view studio for Project

row view project_row for Project

row view media_row for Media

/// What the device answered when it was asked what a file is.
type Probed {
    kind: Text = "video"
    duration: Float = 0.0
    width: Int = 0
    height: Int = 0
    fps: Float = 0.0
    has_audio: Bool = false
    codec: Text = ""
}

type ProbeAsk {
    url: Text
}

type StillAsk {
    /// The cut, as `json.encode(shot(p))` writes it.
    project: Text
    at: Float
    width: Int
    height: Int
}

type StillAnswer {
    url: Text
}

type WaveAsk {
    url: Text
    buckets: Int
}

type Peaks {
    peaks: List<Float>
}

type RenderAsk {
    /// The cut, as `json.encode(shot(p))` writes it.
    project: Text
    resolution: Text
    container: Text
    fps: Int
    name: Text
}

type JobAnswer {
    job: Text
}

/// A cut played live: the device composites it from the playhead and mixes the sound for the
/// same moment, and the window shows each frame as it arrives.
type LiveAsk {
    /// The cut, as `json.encode(shot(p))` writes it.
    project: Text
    /// Where the playhead starts, in timeline seconds.
    from: Float
    /// Timeline seconds a second; 1 is normal speed and a negative rate runs backwards.
    rate: Float
    width: Int
    height: Int
    /// Whether the device plays the cut's sound as well as its picture.
    sound: Bool
}

/// The cut as it now is, for a live play already running: an edit is seen as it is made.
type CutAsk {
    job: Text
    project: Text
}

/// What a live play says of itself: where its playhead is, and what the mix it has heard so far
/// measured.
type LiveWord {
    at: Float = -1.0
    /// How far over full scale the mix went, in decibels; 0 when it did not.
    over_db: Float = 0.0
    /// The timeline seconds where it went over, in order.
    overs: List<Float>
    /// The tracks that were over on their own.
    tracks: List<Text>
}

/// What the device answers about a cut's whole mix.
type MixAnswer {
    over_db: Float = 0.0
    overs: List<Float>
    tracks: List<Text>
}

/// A cut whose mix is asked for.
type MixAsk {
    project: Text
}

/// A short piece of the cut's sound where the playhead was dragged.
type ScrubAsk {
    project: Text
    at: Float
    seconds: Float
}

/// The cut as the device reads it: plain values, with the names the engine knows.
type Shot {
    name: Text
    fps: Float
    width: Int
    height: Int
    mark_in: Float
    mark_out: Float
    /// One JSON text a source; each is a `ShotMedia` written out.
    media: List<Text>
    /// One JSON text a track; each is a `ShotTrack` written out.
    tracks: List<Text>
    /// One JSON text a clip; each is a `ShotClip` written out.
    clips: List<Text>
    /// One JSON text a marker; each is a `ShotMarker` written out.
    markers: List<Text>
    master_gain_db: Float = 0.0
    master_limiter: Bool = true
}

type ShotMedia {
    media_id: Text
    name: Text
    kind: Text
    duration: Float
    width: Int
    height: Int
    fps: Float
    palette: Int
    path: Text
    has_audio: Bool
    /// A title's words; empty for every decoded source.
    content: Text
    size: Float
    color: List<Float>
    align: Text
    font: Text
    bold: Bool
    italic: Bool
    backdrop: Float
    weight: Int = 0
    tracking: Float = 0.0
    line_height: Float = 1.25
    plate_padding: Float = 0.0
    plate_radius: Float = 0.012
    shape_kind: Text = "rect"
    stroke_width: Float = 0.0
    shader_wgsl: Text = ""
}

type ShotTrack {
    track_id: Text
    name: Text
    kind: Text
    index: Int
    muted: Bool
    solo: Bool
    locked: Bool
    gain_db: Float
    pan: Float
    eq_preset: Text = "flat"
    ducking: Bool = false
}

type ShotClip {
    clip_id: Text
    track: Text
    media: Text
    start: Float
    in_point: Float
    out_point: Float
    opacity: Float
    volume: Float
    pan: Float = 0.0
    transition: Text
    transition_duration: Float
    fade_in: Float
    fade_out: Float
    palette: Int
    speed_rate: Float
    speed_reverse: Bool
    brightness: Float
    contrast: Float
    saturation: Float
    exposure: Float = 0.5
    temperature: Float = 0.5
    tint: Float = 0.5
    highlights: Float = 0.5
    shadows: Float = 0.5
    vignette: Float = 0.0
    scale_x: Float
    scale_y: Float
    pos_x: Float
    pos_y: Float
    rotation: Float
    anchor_x: Float
    anchor_y: Float
    crop_left: Float
    crop_right: Float
    crop_top: Float
    crop_bottom: Float
    corner_radius: Float
    shadow_opacity: Float
    border_width: Float
    /// One JSON text an effect, in stack order.
    effects: List<Text>
    /// One channel's tone curve: its points' x and y, each 0..1, in ascending x.
    curve_master: List<Float>
    curve_red: List<Float>
    curve_green: List<Float>
    curve_blue: List<Float>
    /// How much of the curve is mixed in: 0 bypasses it, 1 is the curve as drawn.
    curve_mix: Float
    /// One JSON text a key, in clip-local seconds.
    keys: List<Text>
    key_enabled: Bool
    key_color: List<Float>
    key_tolerance: Float
    key_softness: Float
    key_spill: Float
    mask_shape: Text
    mask_x: Float
    mask_y: Float
    mask_w: Float
    mask_h: Float
    mask_rotation: Float
    mask_feather: Float
    mask_invert: Bool
    link: Text
    link_follows: Bool
    sound_split: Bool
}

type ShotEffect {
    effect_id: Text
    form: Text
    amount: Float
}

type ShotKey {
    param: Text
    t: Float
    v: Float
    interp: Text
}

/// One source's picture at `at`, kept: a filmstrip frame.
type ThumbAsk {
    url: Text
    at: Float
    width: Int
    height: Int
}

/// The colour of the cut's frame at (x, y), in fractions of its box.
type SampleAsk {
    project: Text
    at: Float
    x: Float
    y: Float
}

type SampleAnswer {
    red: Float
    green: Float
    blue: Float
}

type ShotMarker {
    marker_id: Text
    t: Float
    name: Text
    palette: Int
    note: Text
}

/// A project file as it is written: what a person hands to someone else.
type Saved (label: "Saved project", noun: "project") {
    name: Text = ""
    fps: Float = 30.0
    width: Int = 1920
    height: Int = 1080
    mark_in: Float = -1.0
    mark_out: Float = -1.0
    /// One JSON text a source.
    media: List<Text>
    /// One JSON text a track.
    tracks: List<Text>
    /// One JSON text a clip.
    clips: List<Text>
    /// One JSON text a marker.
    markers: List<Text>
}

type SavedMedia {
    name: Text = ""
    form: Text = "video"
    duration: Float = 0.0
    width: Int = 0
    height: Int = 0
    fps: Float = 0.0
    palette: Int = 0
    path: Text = ""
    has_audio: Bool = false
    words: Text = ""
    size: Float = 0.12
    red: Float = 1.0
    green: Float = 1.0
    blue: Float = 1.0
    alpha: Float = 1.0
    align: Text = "centre"
    bold: Bool = true
    italic: Bool = false
    backdrop: Float = 0.0
    font: Text = ""
    weight: Int = 0
    tracking: Float = 0.0
    line_height: Float = 1.25
    plate_padding: Float = 0.0
    plate_radius: Float = 0.012
    shape_kind: Text = "rect"
    stroke_width: Float = 0.0
    shader_wgsl: Text = ""
}

type SavedTrack {
    name: Text = "Track"
    form: Text = "video"
    index: Int = 1
    muted: Bool = false
    solo: Bool = false
    locked: Bool = false
    gain_db: Float = 0.0
    pan: Float = 0.0
    eq_preset: Text = "flat"
    ducking: Bool = false
}

type SavedClip {
    name: Text = ""
    track: Int = 0
    media: Int = 0
    start: Float = 0.0
    in_point: Float = 0.0
    out_point: Float = 0.0
    opacity: Float = 1.0
    volume: Float = 1.0
    pan: Float = 0.0
    transition: Text = ""
    transition_duration: Float = 0.0
    fade_in: Float = 0.0
    fade_out: Float = 0.0
    speed_rate: Float = 1.0
    reverse: Bool = false
    brightness: Float = 0.5
    contrast: Float = 0.5
    saturation: Float = 0.5
    exposure: Float = 0.5
    temperature: Float = 0.5
    tint: Float = 0.5
    highlights: Float = 0.5
    shadows: Float = 0.5
    vignette: Float = 0.0
    scale_x: Float = 1.0
    scale_y: Float = 1.0
    pos_x: Float = 0.0
    pos_y: Float = 0.0
    rotation: Float = 0.0
    anchor_x: Float = 0.5
    anchor_y: Float = 0.5
    crop_left: Float = 0.0
    crop_right: Float = 0.0
    crop_top: Float = 0.0
    crop_bottom: Float = 0.0
    corner_radius: Float = 0.0
    shadow_opacity: Float = 0.0
    border_width: Float = 0.0
    key_enabled: Bool = false
    key_tolerance: Float = 0.22
    key_softness: Float = 0.1
    key_spill: Float = 0.5
    mask_shape: Text = ""
    mask_x: Float = 0.0
    mask_y: Float = 0.0
    mask_w: Float = 0.6
    mask_h: Float = 0.6
    mask_rotation: Float = 0.0
    mask_feather: Float = 0.12
    mask_invert: Bool = false
    link: Text = ""
    palette: Int = 0
    key_red: Float = 0.06
    key_green: Float = 0.72
    key_blue: Float = 0.2
    /// One JSON text a key of the clip.
    keys: List<Text>
    /// One JSON text an effect of the clip, in stack order.
    effects: List<Text>
    /// One channel's tone curve, as x and y pairs, each 0..1.
    curve_master: List<Float>
    curve_red: List<Float>
    curve_green: List<Float>
    curve_blue: List<Float>
    /// How much of the curve is mixed in: 0 bypasses it, 1 is the curve as drawn.
    curve_mix: Float = 1.0
}

/// Clips as a copy puts them on the person's clipboard: each with the source and track it came
/// from, so a paste into the same cut finds them again.
type Copied {
    kind: Text = ""
    clips: List<Text>
}

/// One copied clip: its look and timing, and where it came from.
type CopiedClip {
    clip: SavedClip
    media: Text = ""
    path: Text = ""
    track: Text = ""
    form: Text = ""
}

type SavedMarker {
    name: Text = ""
    t: Float = 0.0
    palette: Int = 3
    note: Text = ""
}

// ---------------------------------------------------------------- what a source and a track are
fn form_name(f: Form) -> Text {
    if f == .audio {
        "audio"
    } else if f == .image {
        "image"
    } else if f == .title { "text" } else if f == .shape { "shape" } else { "video" }
}

fn form_of(name: Text) -> Form {
    if name == "audio" {
        .audio
    } else if name == "image" {
        .image
    } else if name == "text" { .title } else if name == "shape" { .shape } else { .video }
}

fn form_words(f: Form) -> Text {
    if f == .audio {
        std.say("Sound")
    } else if f == .image {
        std.say("Still")
    } else if f == .title {
        std.say("Title")
    } else if f == .shape { std.say("Shape") } else { std.say("Video") }
}

fn track_form(f: Form) -> Text {
    if f == .audio { "audio" } else { "video" }
}

fn align_name(a: Align) -> Text {
    if a == .left { "Left" } else if a == .right { "Right" } else { "Center" }
}

/// Where a fraction of a picture sits among the anchor's stops: 0, 1 or 2 across or down, and
/// -1 when it is none of them.
fn anchor_stop(at: Float) -> Int {
    if (at - 0.0).abs() < 0.01 {
        0
    } else if (at - 0.5).abs() < 0.01 { 1 } else if (at - 1.0).abs() < 0.01 { 2 } else { -1 }
}

/// Which stop of the anchor's grid row `row` is chosen, or 3 for none: the value the
/// inspector's three rows of segments take.
fn anchor_row(c: Clip, row: Int) -> Int {
    let column = anchor_stop(c.anchor_x)
    if anchor_stop(c.anchor_y) != row or column < 0 { 3 } else { column }
}

fn align_of(name: Text) -> Align {
    if name == "left" { .left } else if name == "right" { .right } else { .centre }
}

// ---------------------------------------------------------------- the cut as the engine reads it
fn shot(p: Project) -> Shot {
    Shot(
        name: p.name,
        fps: p.fps,
        width: p.width,
        height: p.height,
        mark_in: p.mark_in,
        mark_out: p.mark_out,
        media: p.media.map(m -> json.encode(shot_media(m))),
        tracks: p.tracks.map(t -> json.encode(shot_track(t))),
        clips: p.clips.map(c -> json.encode(shot_clip(c))),
        markers: p.markers.map(k -> json.encode(shot_marker(k))),
        master_gain_db: p.master_gain_db,
        master_limiter: p.master_limiter,
    )
}

fn shot_media(m: Media) -> ShotMedia {
    ShotMedia(
        media_id: m.id(),
        name: m.name,
        kind: form_name(m.form),
        duration: m.duration,
        width: m.width,
        height: m.height,
        fps: m.fps,
        palette: m.palette,
        path: m.path,
        has_audio: m.has_audio,
        content: if m.form == .title { m.words } else { "" },
        size: m.size,
        color: [m.red, m.green, m.blue, m.alpha],
        align: align_name(m.align),
        font: m.font,
        bold: m.bold,
        italic: m.italic,
        backdrop: m.backdrop,
        weight: m.weight,
        tracking: m.tracking,
        line_height: m.line_height,
        plate_padding: m.plate_padding,
        plate_radius: m.plate_radius,
        shape_kind: m.shape_kind,
        stroke_width: m.stroke_width,
        shader_wgsl: m.shader_wgsl,
    )
}

fn shot_track(t: Track) -> ShotTrack {
    ShotTrack(
        track_id: t.id(),
        name: t.name,
        kind: track_form(t.form),
        index: t.index,
        muted: t.muted,
        solo: t.solo,
        locked: t.locked,
        gain_db: t.gain_db,
        pan: t.pan,
        eq_preset: t.eq_preset,
        ducking: t.ducking,
    )
}

fn shot_clip(c: Clip) -> ShotClip {
    ShotClip(
        clip_id: c.id(),
        track: c.track.id(),
        media: c.media.id(),
        start: c.start,
        in_point: c.in_point,
        out_point: c.out_point,
        opacity: c.opacity,
        volume: c.volume,
        pan: c.pan,
        transition: c.transition,
        transition_duration: c.transition_duration,
        fade_in: c.fade_in,
        fade_out: c.fade_out,
        palette: c.palette,
        speed_rate: c.speed_rate,
        speed_reverse: c.reverse,
        brightness: c.brightness,
        contrast: c.contrast,
        saturation: c.saturation,
        exposure: c.exposure,
        temperature: c.temperature,
        tint: c.tint,
        highlights: c.highlights,
        shadows: c.shadows,
        vignette: c.vignette,
        scale_x: c.scale_x,
        scale_y: c.scale_y,
        pos_x: c.pos_x,
        pos_y: c.pos_y,
        rotation: c.rotation,
        anchor_x: c.anchor_x,
        anchor_y: c.anchor_y,
        crop_left: c.crop_left,
        crop_right: c.crop_right,
        crop_top: c.crop_top,
        crop_bottom: c.crop_bottom,
        corner_radius: c.corner_radius,
        shadow_opacity: c.shadow_opacity,
        border_width: c.border_width,
        effects: c.effects.map(
            e -> json.encode(ShotEffect(effect_id: e.id(), form: e.form, amount: e.amount)),
        ),
        curve_master: c.curve_master,
        curve_red: c.curve_red,
        curve_green: c.curve_green,
        curve_blue: c.curve_blue,
        curve_mix: c.curve_mix,
        keys: c.keys.map(
            k -> json.encode(ShotKey(param: k.param, t: k.t, v: k.v, interp: k.interp)),
        ),
        key_enabled: c.key_enabled,
        key_color: [c.key_red, c.key_green, c.key_blue],
        key_tolerance: c.key_tolerance,
        key_softness: c.key_softness,
        key_spill: c.key_spill,
        mask_shape: c.mask_shape,
        mask_x: c.mask_x,
        mask_y: c.mask_y,
        mask_w: c.mask_w,
        mask_h: c.mask_h,
        mask_rotation: c.mask_rotation,
        mask_feather: c.mask_feather,
        mask_invert: c.mask_invert,
        link: c.link,
        link_follows: c.link_follows,
        sound_split: c.sound_split,
    )
}

fn shot_marker(k: Marker) -> ShotMarker {
    ShotMarker(marker_id: k.id(), t: k.t, name: k.name, palette: k.palette, note: k.note)
}

fn saved(p: Project) -> Saved {
    Saved(
        name: p.name,
        fps: p.fps,
        width: p.width,
        height: p.height,
        mark_in: p.mark_in,
        mark_out: p.mark_out,
        media: p.media.map(
            m -> json.encode(
                SavedMedia(
                    name: m.name,
                    form: form_name(m.form),
                    duration: m.duration,
                    width: m.width,
                    height: m.height,
                    fps: m.fps,
                    palette: m.palette,
                    path: m.path,
                    has_audio: m.has_audio,
                    words: m.words,
                    size: m.size,
                    red: m.red,
                    green: m.green,
                    blue: m.blue,
                    alpha: m.alpha,
                    align: if m.align == .left {
                        "left"
                    } else if m.align == .right { "right" } else { "centre" },
                    bold: m.bold,
                    italic: m.italic,
                    backdrop: m.backdrop,
                    font: m.font,
                    weight: m.weight,
                    tracking: m.tracking,
                    line_height: m.line_height,
                    plate_padding: m.plate_padding,
                    plate_radius: m.plate_radius,
                    shape_kind: m.shape_kind,
                    stroke_width: m.stroke_width,
                    shader_wgsl: m.shader_wgsl,
                ),
            ),
        ),
        tracks: p.tracks.map(
            t -> json.encode(
                SavedTrack(
                    name: t.name,
                    form: track_form(t.form),
                    index: t.index,
                    muted: t.muted,
                    solo: t.solo,
                    locked: t.locked,
                    gain_db: t.gain_db,
                    pan: t.pan,
                    eq_preset: t.eq_preset,
                    ducking: t.ducking,
                ),
            ),
        ),
        clips: p.clips.map(c -> json.encode(saved_clip(p, c))),
        markers: p.markers.map(
            k -> json.encode(SavedMarker(name: k.name, t: k.t, palette: k.palette, note: k.note)),
        ),
    )
}

/// A clip as a saved project and a copy keep it.
fn saved_clip(p: Project, c: Clip) -> SavedClip {
    SavedClip(
        name: c.name,
        track: index_of_track(p, c.track),
        media: index_of_media(p, c.media),
        start: c.start,
        in_point: c.in_point,
        out_point: c.out_point,
        opacity: c.opacity,
        volume: c.volume,
        pan: c.pan,
        transition: c.transition,
        transition_duration: c.transition_duration,
        fade_in: c.fade_in,
        fade_out: c.fade_out,
        speed_rate: c.speed_rate,
        reverse: c.reverse,
        brightness: c.brightness,
        contrast: c.contrast,
        saturation: c.saturation,
        exposure: c.exposure,
        temperature: c.temperature,
        tint: c.tint,
        highlights: c.highlights,
        shadows: c.shadows,
        vignette: c.vignette,
        scale_x: c.scale_x,
        scale_y: c.scale_y,
        pos_x: c.pos_x,
        pos_y: c.pos_y,
        rotation: c.rotation,
        anchor_x: c.anchor_x,
        anchor_y: c.anchor_y,
        crop_left: c.crop_left,
        crop_right: c.crop_right,
        crop_top: c.crop_top,
        crop_bottom: c.crop_bottom,
        corner_radius: c.corner_radius,
        shadow_opacity: c.shadow_opacity,
        border_width: c.border_width,
        key_enabled: c.key_enabled,
        key_tolerance: c.key_tolerance,
        key_softness: c.key_softness,
        key_spill: c.key_spill,
        mask_shape: c.mask_shape,
        mask_x: c.mask_x,
        mask_y: c.mask_y,
        mask_w: c.mask_w,
        mask_h: c.mask_h,
        mask_rotation: c.mask_rotation,
        mask_feather: c.mask_feather,
        mask_invert: c.mask_invert,
        link: c.link,
        palette: c.palette,
        key_red: c.key_red,
        key_green: c.key_green,
        key_blue: c.key_blue,
        keys: c.keys.map(
            k -> json.encode(ShotKey(param: k.param, t: k.t, v: k.v, interp: k.interp)),
        ),
        effects: c.effects.map(
            e -> json.encode(ShotEffect(effect_id: e.id(), form: e.form, amount: e.amount)),
        ),
        curve_master: c.curve_master,
        curve_red: c.curve_red,
        curve_green: c.curve_green,
        curve_blue: c.curve_blue,
        curve_mix: c.curve_mix,
    )
}

/// Makes the clip `c` keeps on `track`, of `media`, at `start`, with its keys and effects.
action restore_clip(
    p: Project,
    saved: Text (label: "Saved project"),
    track: Track,
    media: Media,
    start: Float,
    link: Text,
) -> Option<Clip> {
    let c = match json.decode<SavedClip>(saved) {
        .ok(c) => c,
        .err(_) => {
            return .none
        }
    }
    let made = p.clips.insert(
        Clip(
            name: c.name,
            track: track,
            media: media,
            start: start,
            in_point: c.in_point,
            out_point: c.out_point,
            opacity: c.opacity,
            volume: c.volume,
            pan: c.pan,
            transition: c.transition,
            transition_duration: c.transition_duration,
            fade_in: c.fade_in,
            fade_out: c.fade_out,
            palette: c.palette,
            speed_rate: c.speed_rate,
            reverse: c.reverse,
            brightness: c.brightness,
            contrast: c.contrast,
            saturation: c.saturation,
            exposure: c.exposure,
            temperature: c.temperature,
            tint: c.tint,
            highlights: c.highlights,
            shadows: c.shadows,
            vignette: c.vignette,
            scale_x: c.scale_x,
            scale_y: c.scale_y,
            pos_x: c.pos_x,
            pos_y: c.pos_y,
            rotation: c.rotation,
            anchor_x: c.anchor_x,
            anchor_y: c.anchor_y,
            crop_left: c.crop_left,
            crop_right: c.crop_right,
            crop_top: c.crop_top,
            crop_bottom: c.crop_bottom,
            corner_radius: c.corner_radius,
            shadow_opacity: c.shadow_opacity,
            border_width: c.border_width,
            key_enabled: c.key_enabled,
            key_tolerance: c.key_tolerance,
            key_softness: c.key_softness,
            key_spill: c.key_spill,
            key_red: c.key_red,
            key_green: c.key_green,
            key_blue: c.key_blue,
            mask_shape: c.mask_shape,
            mask_x: c.mask_x,
            mask_y: c.mask_y,
            mask_w: c.mask_w,
            mask_h: c.mask_h,
            mask_rotation: c.mask_rotation,
            mask_feather: c.mask_feather,
            mask_invert: c.mask_invert,
            curve_master: c.curve_master,
            curve_red: c.curve_red,
            curve_green: c.curve_green,
            curve_blue: c.curve_blue,
            curve_mix: c.curve_mix,
            link: link,
        ),
    )
    for text in c.keys {
        match json.decode<ShotKey>(text) {
            .ok(key) => made.keys.insert(
                Key(param: key.param, t: key.t, v: key.v, interp: key.interp),
            ),
            .err(_) => {}
        }
    }
    for text in c.effects {
        match json.decode<ShotEffect>(text) {
            .ok(effect) => made.effects.insert(Effect(form: effect.form, amount: effect.amount)),
            .err(_) => {}
        }
    }
    .some(made)
}

fn index_of_media(p: Project, m: Media) -> Int {
    p.media.index_of(m) ?? 0
}

fn index_of_track(p: Project, t: Track) -> Int {
    p.tracks.index_of(t) ?? 0
}

/// The shortest clip a trim or a split may leave, in seconds.
// ---------------------------------------------------------------- the editing math
fn smallest() -> Float {
    0.1
}

/// How fast a clip plays; never slower than the engine accepts.
fn rate(c: Clip) -> Float {
    if c.speed_rate < 0.05 { 0.05 } else { c.speed_rate }
}

/// How much of the timeline a clip takes.
fn shown(c: Clip) -> Float {
    (c.out_point - c.in_point) / rate(c)
}

fn clip_end(c: Clip) -> Float {
    c.start + shown(c)
}

/// How long the cut runs.
fn total(p: Project) -> Float {
    let ends = p.clips.map(c -> clip_end(c)).sort_by(x -> x)
    ends.last() ?? 0.0
}

/// Where a render starts and ends: the marks when they are set, the whole cut otherwise.
fn render_from(p: Project) -> Float {
    if p.mark_in < 0.0 { 0.0 } else { p.mark_in }
}

fn render_to(p: Project) -> Float {
    if p.mark_out < 0.0 { total(p) } else { p.mark_out }
}

/// The tracks in the order the timeline draws them: video over sound, each by its index.
fn ordered_tracks(p: Project) -> List<Track> {
    [
        p.tracks.filter(t -> t.form == .video).sort_by(t -> t.index),
        p.tracks.filter(t -> t.form == .audio).sort_by(t -> t.index),
    ]
        .flat_map(x -> x)
}

/// The playhead `frames` frames from `at` on the cut's own rate, never before the start: one
/// step of the transport is one frame of the picture the cut is in.
fn stepped(p: Project, at: Float, frames: Int) -> Float {
    let fps = if p.fps > 0.0 { p.fps } else { 30.0 }
    let frame = (at.max(0.0) * fps).round() + frames
    (frame.to_float() / fps).max(0.0)
}

/// A moment on the cut, rounded to the frame it is nearest.
fn snap_time(p: Project, t: Float) -> Float {
    if p.fps <= 0.0 {
        return t.max(0.0)
    }
    (t * p.fps).round().max(0).to_float() / p.fps
}

fn overlaps(p: Project, track: Track, start: Float, end: Float, except: Text) -> Bool {
    p.clips.any(
        c -> c.track == track and c.id() != except and c.start < end and clip_end(c) > start,
    )
}

/// The first free place on `track` at or after `at` where `length` fits.
fn free_at(p: Project, track: Track, at: Float, length: Float) -> Float {
    let later = p.clips.filter(c -> c.track == track and clip_end(c) > at).sort_by(c -> c.start)
    if let c = later.first() {
        if c.start >= at + length {
            at
        } else {
            free_at(p, track, c.start + shown(c), length)
        }
    } else { at }
}

fn clip_named(p: Project, id: Text) -> Option<Clip> {
    p.clips.find(c -> c.id() == id)
}

/// Cuts a clip in two at `at`, each half keeping the source its own part shows.
action split_at(p: Project, c: Clip, at: Float) (did: "split a clip") {
    let into = (at - c.start) * rate(c)
    let source = c.in_point + into
    if source - c.in_point < smallest() or c.out_point - source < smallest() {
        return
    }
    p.clips.insert(
        Clip(
            name: "{c.name} (2)",
            track: c.track,
            media: c.media,
            start: at,
            in_point: source,
            out_point: c.out_point,
            opacity: c.opacity,
            volume: c.volume,
            palette: c.palette,
            speed_rate: c.speed_rate,
            reverse: c.reverse,
            brightness: c.brightness,
            contrast: c.contrast,
            saturation: c.saturation,
            scale_x: c.scale_x,
            scale_y: c.scale_y,
            pos_x: c.pos_x,
            pos_y: c.pos_y,
            rotation: c.rotation,
            fade_in: c.fade_in,
            fade_out: c.fade_out,
            transition: c.transition,
            transition_duration: c.transition_duration,
            key_enabled: c.key_enabled,
            key_tolerance: c.key_tolerance,
            key_softness: c.key_softness,
            key_spill: c.key_spill,
            mask_shape: c.mask_shape,
            mask_x: c.mask_x,
            mask_y: c.mask_y,
            mask_w: c.mask_w,
            mask_h: c.mask_h,
            mask_rotation: c.mask_rotation,
            mask_feather: c.mask_feather,
            mask_invert: c.mask_invert,
            curve_master: c.curve_master,
            curve_red: c.curve_red,
            curve_green: c.curve_green,
            curve_blue: c.curve_blue,
            curve_mix: c.curve_mix,
            link: c.link,
            link_follows: c.link_follows,
            sound_split: c.sound_split,
        ),
    )
    c.out_point = source
    redraw(p)
}

/// The clips of one link group.
fn linked(p: Project, link: Text) -> List<Clip> {
    if link == "" { [] } else { p.clips.filter(c -> c.link == link) }
}

fn a_free_link(p: Project) -> Text {
    "{p.id()}-{p.clips.len()}"
}

/// Moves `c` (and its linked sound with it) to `start`, refusing an overlap.
action shifted(p: Project, c: Clip, start: Float) -> Bool (did: "moved a clip") {
    let to = snap_time(p, start.max(0.0))
    let delta = to - c.start
    let moving = if c.link == "" { [c] } else { linked(p, c.link) }
    for one in moving {
        if overlaps(p, one.track, one.start + delta, clip_end(one) + delta, one.id()) {
            trouble(p, "There is no room there")
            return false
        }
    }
    for one in moving {
        one.start = snap_time(p, (one.start + delta).max(0.0))
    }
    redraw(p)
    true
}

// ---------------------------------------------------------------- the engine's answers
action trouble(p: Project, why: Text) {
    p.trouble = why
}

action clear_trouble(p: Project) (label: "Dismiss") {
    p.trouble = ""
}

/// Asks the device what a file is, adds it as a source and draws its swatch and waveform. What
/// the device said when it could not be added, or empty when it was: a batch names each file
/// that did not arrive and why, so a person knows what to do about it.
action absorb(p: Project, file: File) -> Text (did: "added a source") {
    let asked = engine.call("probe", json.encode(ProbeAsk(url: file.url)))
    match asked {
        .err(why) => why,
        .ok(text) => match json.decode<Probed>(text) {
            .err(why) => why,
            .ok(probed) => {
                let made = p.media.insert(
                    Media(
                        name: file.name,
                        form: form_of(probed.kind),
                        duration: if probed.kind == "image" { 5.0 } else { probed.duration },
                        width: probed.width,
                        height: probed.height,
                        fps: probed.fps,
                        path: file.url,
                        has_audio: probed.has_audio,
                        palette: p.media.len(),
                    ),
                )
                adopt_probe(p, made, text)
                draw_swatch(made, 200)
                if made.has_audio or made.form == .audio { hear(made) }
                ""
            }
        },
    }
}

/// Writes what the device read of a source onto it, as the engine said it: what it is, how long
/// it runs, its size and rate, and whether it carries sound. An action is handed the engine's
/// words rather than the decoded `Probed`, which is a value no resource holds.
action adopt_probe(p: Project, m: Media, said: Text) {
    match json.decode<Probed>(said) {
        .err(why) => mark_missing(p, m, why),
        .ok(probed) => {
            m.form = form_of(probed.kind)
            m.duration = if probed.kind == "image" { 5.0 } else { probed.duration }
            m.width = probed.width
            m.height = probed.height
            m.fps = probed.fps
            m.has_audio = probed.has_audio
            if not p.explicit_format and probed.width > 0 and probed.height > 0 {
                p.width = probed.width
                p.height = probed.height
                if probed.fps > 0.0 {
                    p.fps = probed.fps
                }
            }
        }
    }
    ""
}

/// Checks that a source's bytes are here: reads what they are again, draws its swatch and
/// waveform, and marks it not on this device when the engine cannot reach them.
action refresh_source(p: Project, m: Media) {
    match engine.call("probe", json.encode(ProbeAsk(url: m.path))) {
        .err(why) => mark_missing(p, m, why),
        .ok(text) => match json.decode<Probed>(text) {
            .err(why) => mark_missing(p, m, why),
            .ok(probed) => {
                m.missing = false
                adopt_probe(p, m, text)
                draw_swatch(m, 200)
                if m.has_audio or m.form == .audio { hear(m) }
                trouble(p, "")
                redraw(p)
            }
        },
    }
}

/// Points a source at a file the person chose: the clips are cuts of the source, so they keep
/// it, and the source reads what its new file says.
action relink(p: Project, m: Media, file: File) (icon: .link, label: "Relink the source") {
    match engine.call("probe", json.encode(ProbeAsk(url: file.url))) {
        .err(why) => mark_missing(p, m, why),
        .ok(text) => match json.decode<Probed>(text) {
            .err(why) => mark_missing(p, m, why),
            .ok(probed) => {
                m.path = file.url
                m.name = file.name
                m.missing = false
                m.still = ""
                m.peaks = []
                adopt_probe(p, m, text)
                draw_swatch(m, 200)
                if m.has_audio or m.form == .audio { hear(m) }
                trouble(p, "")
                redraw(p)
            }
        },
    }
}

/// Says the source's bytes are not on this device, and why the engine could not read them.
action mark_missing(p: Project, m: Media, why: Text) {
    m.missing = true
    trouble(p, why)
}

/// The source's picture as the bin shows it.
action draw_swatch(m: Media, width: Int) {
    if m.form == .title {
        return
    }
    let height = (width.to_float() * 9.0 / 16.0).round().max(16)
    match engine.call(
        "still",
        json.encode(
            StillAsk(project: json.encode(one_source(m)), at: 0.0, width: width, height: height),
        ),
    ) {
        .ok(text) => match json.decode<StillAnswer>(text) {
            .ok(answer) => {
                m.still = answer.url
            }
            .err(_) => {}
        },
        .err(_) => {}
    }
}

/// A cut of one source alone, at zero: what a swatch is drawn from.
fn one_source(m: Media) -> Shot {
    Shot(
        name: m.name,
        fps: 30.0,
        width: 1280,
        height: 720,
        mark_in: -1.0,
        mark_out: -1.0,
        media: [json.encode(shot_media(m))],
        tracks: [
            json.encode(
                ShotTrack(
                    track_id: "swatch-track",
                    name: "Swatch",
                    kind: "video",
                    index: 1,
                    muted: false,
                    solo: false,
                    locked: false,
                    gain_db: 0.0,
                    pan: 0.0,
                ),
            ),
        ],
        clips: [
            json.encode(
                ShotClip(
                    clip_id: "swatch-clip",
                    track: "swatch-track",
                    media: m.id(),
                    start: 0.0,
                    in_point: 0.0,
                    out_point: if m.duration > 0.0 { m.duration } else { 5.0 },
                    opacity: 1.0,
                    volume: 1.0,
                    transition: "",
                    transition_duration: 0.0,
                    fade_in: 0.0,
                    fade_out: 0.0,
                    palette: 0,
                    speed_rate: 1.0,
                    speed_reverse: false,
                    brightness: 0.5,
                    contrast: 0.5,
                    saturation: 0.5,
                    scale_x: 1.0,
                    scale_y: 1.0,
                    pos_x: 0.0,
                    pos_y: 0.0,
                    rotation: 0.0,
                    anchor_x: 0.5,
                    anchor_y: 0.5,
                    crop_left: 0.0,
                    crop_right: 0.0,
                    crop_top: 0.0,
                    crop_bottom: 0.0,
                    corner_radius: 0.0,
                    shadow_opacity: 0.0,
                    border_width: 0.0,
                    effects: [],
                    keys: [],
                    key_enabled: false,
                    key_color: [0.0, 0.0, 0.0],
                    key_tolerance: 0.0,
                    key_softness: 0.0,
                    key_spill: 0.0,
                    mask_shape: "",
                    mask_x: 0.0,
                    mask_y: 0.0,
                    mask_w: 0.6,
                    mask_h: 0.6,
                    mask_rotation: 0.0,
                    mask_feather: 0.12,
                    mask_invert: false,
                    link: "",
                    link_follows: true,
                    sound_split: false,
                ),
            ),
        ],
        markers: [],
    )
}

/// The source's loudness across the file, as the waveform draws it.
action hear(m: Media) {
    match engine.call("waveform", json.encode(WaveAsk(url: m.path, buckets: 96))) {
        .ok(text) => match json.decode<Peaks>(text) {
            .ok(answer) => {
                m.peaks = answer.peaks
            }
            .err(_) => {}
        },
        .err(_) => {}
    }
}

/// The frame the preview shows at `at`, drawn by the engine.
action draw_still(p: Project, at: Float) {
    let width = 960
    let height = (width.to_float() * p.height.to_float() / p.width.to_float().max(1.0))
        .round()
        .max(16)
    match engine.call(
        "still",
        json.encode(
            StillAsk(project: json.encode(shot(p)), at: at.max(0.0), width: width, height: height),
        ),
    ) {
        .ok(text) => match json.decode<StillAnswer>(text) {
            .ok(answer) => {
                p.still = answer.url
                p.still_at = at
                p.trouble = ""
            }
            .err(why) => trouble(p, why),
        },
        .err(why) => {
            if not why.contains("is no op") { trouble(p, why) }
        }
    }
}

fn export_name(p: Project, container: Text) -> Text {
    let suffix = if container == "webm" {
        "webm"
    } else if container == "mov" { "mov" } else { "mp4" }
    "{p.name}.{suffix}"
}

/// Starts the render a person saves.
action begin_render(p: Project, resolution: Text, container: Text, fps: Int) {
    if p.job != "" {
        return
    }
    match engine.start(
        "render",
        json.encode(
            RenderAsk(
                project: json.encode(shot(p)),
                resolution: resolution,
                container: container,
                fps: fps,
                name: export_name(p, container),
            ),
        ),
        done: j -> render_done(p, j),
        progress: j -> render_moved(p, j),
    ) {
        .ok(job) => {
            p.job = job
            p.job_done = 0
            p.job_total = 0
            p.format = container
            p.trouble = ""
        }
        .err(why) => trouble(p, why),
    }
}

/// Starts a cut: its shape and its first two tracks.
// ---------------------------------------------------------------- actions
primary action new_project(e: Editor) -> Project (icon: .plus, did: "started a cut") {
    let p = e.projects.insert(Project(name: std.say("Untitled project")))
    p.tracks.insert(Track(name: "V1", form: .video, index: 1))
    p.tracks.insert(Track(name: "A1", form: .audio, index: 1))
    e.open = .some(p)
    p
}

/// Opens the cut the window shows, and draws its first frame where the window has not shown
/// one yet: a cut opens on its picture, not on an empty preview.
action open_project(e: Editor, p: Project) {
    e.open = .some(p)
    if not p.clips.is_empty() and (p.still == "" or p.still_at < 0.0) { draw_still(p, 0.0) }
}

/// The session this window plays through: the one it has, or one made now.
action session(e: Editor) -> playback.Playback {
    if let held = e.playing {
        return held
    }
    let made = e.sessions.insert(playback.Playback())
    e.playing = .some(made)
    made
}

action rename_project(p: Project, name: Text) (did: "renamed a project") {
    p.name = name
}

action forget_project(e: Editor, p: Project) (
    icon: .trash_2,
    label: "Delete project",
    did: "deleted a project",
) {
    if e.open == .some(p) {
        e.open = .none
    }
    e.projects.remove(p)
}

/// Adds every file a person chose or dropped as a source, and says which files did not arrive
/// and what the device said of each.
action import_files(p: Project, files: List<File>) (did: "added sources") {
    let refused: List<Text> = []
    for file in files {
        let why = absorb(p, file)
        if why != "" {
            refused = [refused, ["{file.name}: {why}"]].flat_map(x -> x)
        }
    }
    if refused.is_empty() {
        trouble(p, "")
    } else {
        trouble(p, std.say("Not added: {refused.join("; ")}"))
    }
}

action import_one(p: Project, file: File) (did: "added a source") {
    let why = absorb(p, file)
    trouble(p, why)
}

/// Opens a video, a sound or a picture in a cut of its own: what Files and the person's own
/// system offer the editor for.
action open_media(e: Editor, file: File) -> Project (
    icon: .file_plus,
    label: "Open in the Video Editor",
    opens: [
    "video/mp4",
    "video/quicktime",
    "video/x-matroska",
    "video/webm",
    "audio/mpeg",
    "audio/wav",
    "image/png",
    "image/jpeg",
    .mp4,
    .m4v,
    .mov,
    .mkv,
    .webm,
    .mp3,
    .wav,
    .png,
    .jpg,
    .jpeg,
],
    did: "opened a source",
) {
    let p = e.projects.insert(Project(name: file.name))
    p.tracks.insert(Track(name: "V1", form: .video, index: 1))
    p.tracks.insert(Track(name: "A1", form: .audio, index: 1))
    let why = absorb(p, file)
    if why != "" {
        trouble(p, why)
    } else if let m = p.media.find(x -> x.path == file.url) {
        let track = if m.form == .audio {
            p.tracks.find(t -> t.form == .audio)
        } else { p.tracks.find(t -> t.form == .video) }
        if let track = track { place(p, m, track, 0.0) }
    }
    draw_still(p, 0.0)
    e.open = .some(p)
    p
}

/// Opens a project file a person chose: one undoable edit that makes the cut it holds.
action open_project_file(e: Editor, file: File) -> Project (
    icon: .file_plus,
    label: "Open a project",
    opens: [.tlvp],
    did: "opened a project",
) {
    let text = match file.text() {
        .ok(text) => text,
        .err(why) => {
            let p = e.projects.insert(Project(name: file.name))
            trouble(p, why)
            return p
        }
    }
    import_project_json(e, text)
}

/// Opens a saved `.tlvp` project from its JSON text: one undoable edit that makes the cut it holds.
action import_project_json(e: Editor, text: Text) -> Project (
    icon: .file_plus,
    label: "Import project JSON",
    did: "opened a project",
) {
    let cut = match json.decode<Saved>(text) {
        .ok(cut) => cut,
        .err(why) => {
            let p = e.projects.insert(Project(name: std.say("Untitled project")))
            trouble(p, why)
            return p
        }
    }
    let p = e.projects.insert(
        Project(
            name: if cut.name == "" { std.say("Untitled project") } else { cut.name },
            fps: cut.fps,
            width: cut.width,
            height: cut.height,
            mark_in: cut.mark_in,
            mark_out: cut.mark_out,
        ),
    )
    for text in cut.media {
        let m: Option<SavedMedia> = match json.decode<SavedMedia>(text) {
            .ok(m) => .some(m),
            .err(_) => .none,
        }
        if let m = m {
            p.media.insert(
                Media(
                    name: m.name,
                    form: form_of(m.form),
                    duration: m.duration,
                    width: m.width,
                    height: m.height,
                    fps: m.fps,
                    palette: m.palette,
                    path: m.path,
                    has_audio: m.has_audio,
                    words: m.words,
                    size: m.size,
                    red: m.red,
                    green: m.green,
                    blue: m.blue,
                    alpha: m.alpha,
                    align: align_of(m.align),
                    bold: m.bold,
                    italic: m.italic,
                    backdrop: m.backdrop,
                    font: m.font,
                ),
            )
        }
    }
    for text in cut.tracks {
        let t: Option<SavedTrack> = match json.decode<SavedTrack>(text) {
            .ok(t) => .some(t),
            .err(_) => .none,
        }
        if let t = t {
            p.tracks.insert(
                Track(
                    name: t.name,
                    form: form_of(t.form),
                    index: t.index,
                    muted: t.muted,
                    solo: t.solo,
                    locked: t.locked,
                    gain_db: t.gain_db,
                    pan: t.pan,
                ),
            )
        }
    }
    for text in cut.clips {
        let c: Option<SavedClip> = match json.decode<SavedClip>(text) {
            .ok(c) => .some(c),
            .err(_) => .none,
        }
        if let c = c {
            let track = p.tracks.at(c.track)
            let media = p.media.at(c.media)
            if let track = track {
                if let media = media {
                    restore_clip(p, text, track, media, c.start, c.link)
                }
            }
        }
    }
    for text in cut.markers {
        match json.decode<SavedMarker>(text) {
            .ok(k) => p.markers.insert(
                Marker(name: k.name, t: k.t, palette: k.palette, note: k.note),
            ),
            .err(_) => {}
        }
    }
    draw_still(p, 0.0)
    e.open = .some(p)
    p
}

/// The cut as a file a person keeps: its sources and their places, where they stand on their own
/// device.
action save_project(p: Project) -> File (icon: .download, label: "Save the project") {
    File.of_text("{p.name}.tlvp", json.encode(saved(p)))
}

/// The cut as a film: what an export made.
action export_file(p: Project) -> File (
    icon: .download,
    label: "Save the film",
    did: "saved the film",
) {
    File.at(export_name(p, p.format), p.exported)
}

/// Places `m` on `track` at `at`, in the first place it fits.
action place(p: Project, m: Media, track: Track, at: Float) -> Clip (
    did: "placed a clip on the timeline",
) {
    let length = if m.duration > 0.0 { m.duration } else { 5.0 }
    let start = free_at(p, track, at.max(0.0), length)
    let made = p.clips.insert(
        Clip(
            name: m.name,
            track: track,
            media: m,
            start: snap_time(p, start),
            in_point: 0.0,
            out_point: m.duration,
            palette: m.palette,
        ),
    )
    redraw(p)
    made
}

/// Places the bin's source on the first track of its form, at `at`.
action place_media(p: Project, m: Media, at: Float) -> Option<Clip> (
    did: "placed a clip on the timeline",
) {
    let track = if m.form == .audio {
        p.tracks.find(t -> t.form == .audio)
    } else { p.tracks.find(t -> t.form == .video) }
    if let held = track {
        if held.locked {
            trouble(p, "The track is locked")
            return .none
        }
        return .some(place(p, m, held, at))
    }
    let made = add_track(p, if m.form == .audio { .audio } else { .video })
    return .some(place(p, m, made, at))
}

/// What a drag of the timeline committed: a clip moved or trimmed. A clip moved among `with`, the
/// clips chosen, moves them all.
action commit_drag(p: Project, grab: Text, clip: Text, from: Float, at: Float, with: List<Clip>) {
    let c = match clip_named(p, clip) {
        .some(c) => c,
        .none => {
            return
        }
    }
    if c.track.locked {
        trouble(p, "The track is locked")
        return
    }
    if grab == "move" {
        if with.len() > 1 and with.contains(c) {
            moved(p, with, at - from)
        } else { shifted(p, c, c.start + at - from) }
    } else if grab == "head" {
        let delta = at - from
        let source = (c.in_point + delta * rate(c)).clamp(0.0, c.out_point - smallest() * rate(c))
        let gained = (source - c.in_point) / rate(c)
        if not overlaps(p, c.track, c.start + gained, clip_end(c), c.id()) {
            c.in_point = source
            c.start = snap_time(p, c.start + gained)
        }
    } else if grab == "tail" {
        let delta = at - from
        let still_source = c.media.form == .title
            or c.media.form == .shape
            or c.media.form == .image
        let limit = if still_source { 3600.0 } else { c.media.duration }
        let source = (c.out_point + delta * rate(c)).clamp(c.in_point + smallest() * rate(c), limit)
        let gained = (source - c.out_point) / rate(c)
        if not overlaps(p, c.track, c.start, clip_end(c) + gained, c.id()) {
            c.out_point = source
            if still_source and source > c.media.duration {
                c.media.duration = source
            }
        }
    }
    redraw(p)
}

/// Moves a clip to `start`, as a drag on the timeline lands it, and every other clip among `with`,
/// the clips chosen, by as much. The track `track` names is where the grabbed clip lands: a clip
/// moved alone goes there, and a chosen group moves down or up the rows by the same step, each
/// clip onto the track of its kind that is open and has room for it after the move.
action move_to(p: Project, c: Clip, start: Float, track: Text, with: List<Clip>) (
    did: "moved a clip",
) {
    let alone = not (with.len() > 1 and with.contains(c))
    let moving = with_links(p, if alone { [c] } else { with })
    let snapped = snap_time(p, start.max(0.0))
    if alone {
        if let t = p.tracks.find(x -> x.id() == track) {
            if t != c.track and t.form == c.track.form and not t.locked {
                if not overlaps(p, t, snapped, snapped + shown(c), c.id()) {
                    c.track = t
                    c.start = snapped
                    redraw(p)
                    return
                }
            }
        }
    }
    let shift = start - c.start
    let landed = if alone { shifted(p, c, start) } else { moved(p, moving, shift) }
    if not landed {
        return
    }
    if let t = p.tracks.find(x -> x.id() == track) {
        if t != c.track and t.form == c.track.form and not t.locked {
            let rows = ordered_tracks(p)
            let step = (rows.index_of(t) ?? 0) - (rows.index_of(c.track) ?? 0)
            for one in moving {
                let landing = rows.at((rows.index_of(one.track) ?? 0) + step)
                if let landing = landing {
                    if landing.form == one.track.form
                        and not landing.locked
                        and not overlaps(p, landing, one.start, clip_end(one), one.id()) {
                        one.track = landing
                    }
                }
            }
            redraw(p)
        }
    }
}

/// Trims a clip to start at `start` and last `length`, as a drag on its edge on the timeline
/// lands it: adjusts head when `start` moved, and tail when the resulting duration differs.
action trim_to(p: Project, c: Clip, start: Float, length: Float) (did: "trimmed a clip") {
    let target_start = snap_time(p, start.max(0.0))
    if (target_start - c.start).abs() > 0.0001 {
        commit_drag(p, "head", c.id(), c.start, target_start, [])
    }
    let target_end = c.start + length.max(smallest())
    if (target_end - clip_end(c)).abs() > 0.0001 {
        commit_drag(p, "tail", c.id(), clip_end(c), target_end, [])
    }
}

/// Moves a marker to `at`, on the frame nearest it.
action move_marker(p: Project, k: Marker, at: Float) (did: "moved a marker") {
    k.t = snap_time(p, at)
}

/// The clips `cs` and every clip linked to one of them: what moves or goes with them.
fn with_links(p: Project, cs: List<Clip>) -> List<Clip> {
    p.clips.filter(c -> cs.contains(c) or c.link != "" and cs.any(x -> x.link == c.link))
}

/// Moves the clips `cs`, and the sound linked to them, by `by` seconds together, refusing an
/// overlap with a clip that stays.
action moved(p: Project, cs: List<Clip>, by: Float) -> Bool (did: "moved a clip") {
    let moving = with_links(p, cs)
    if moving.any(c -> c.track.locked) {
        trouble(p, "The track is locked")
        return false
    }
    let delta = by.max(0.0 - (moving.map(c -> c.start).sort_by(t -> t).first() ?? 0.0))
    for one in moving {
        let start = one.start + delta
        let end = clip_end(one) + delta
        if p.clips.any(
            c -> c.track == one.track
                and not moving.contains(c)
                and c.start < end
                and clip_end(c) > start,
        ) {
            trouble(p, "There is no room there")
            return false
        }
    }
    for one in moving {
        one.start = snap_time(p, (one.start + delta).max(0.0))
    }
    redraw(p)
    true
}

/// Cuts the clip at the playhead in two.
action split_clip(p: Project, c: Clip, at: Float) (did: "split a clip") {
    if c.track.locked {
        trouble(p, "The track is locked")
        return
    }
    split_at(p, c, snap_time(p, at))
}

/// Cuts every clip the playhead stands on.
action cut_at(p: Project, at: Float) {
    for c in p.clips.filter(x -> x.start < at and clip_end(x) > at) {
        if not c.track.locked { split_at(p, c, snap_time(p, at)) }
    }
}

/// The clips on screen at `at`, the bottom-most visible video track's first: the two angles a
/// side-by-side frame is made of, and no more.
fn cut_sides(p: Project, at: Float) -> List<Clip> {
    let soloing = p.tracks.any(t -> t.form == .video and t.solo)
    let video = p.tracks
        .filter(t -> t.form == .video and not t.muted and (not soloing or t.solo))
        .sort_by(t -> t.index)
    let sides: List<Clip> = []
    for t in video {
        if sides.len() < 2 {
            if let c = p.clips
                    .filter(
                        x -> x.track == t and x.start <= at and clip_end(x) > at,
                    )
                    .sort_by(x -> x.start)
                    .at(0) {
                sides = [sides, [c]].flat_map(x -> x)
            }
        }
    }
    sides
}

/// Whether the clip `c` stands on the left or the right half of the frame, as the two angles
/// were placed.
fn on_side(c: Clip) -> Bool {
    let half = c.scale_x == 0.5 and c.scale_y == 1.0 and c.pos_y == 0.0 and c.anchor_y == 0.5
    half and (c.pos_x == -0.25 and c.anchor_x == 0.0 or c.pos_x == 0.25 and c.anchor_x == 1.0)
}

/// Whether the two pictures that meet at `at` could be placed side by side there: both visible,
/// neither track locked, and at least one of them not on its side already.
fn side_by_side_available(p: Project, at: Float) -> Bool {
    let sides = cut_sides(p, at)
    sides.len() == 2 and not sides.any(c -> c.track.locked) and sides.any(c -> not on_side(c))
}

/// Places the two angles that meet at `at` side by side: the bottom-most visible video track
/// takes the left half of the frame and the next one the right, so two camera angles of one
/// moment play together.
action place_two_angles(p: Project, at: Float) (
    icon: .columns_2,
    label: "Place side by side",
    did: "placed two angles side by side",
) {
    require cut_sides(p, at).len() == 2 "Two pictures have to meet at that time"
    require not cut_sides(p, at).any(c -> c.track.locked) "The track is locked"
    require side_by_side_available(p, at) "The two pictures already sit side by side there"
    let sides = cut_sides(p, at)
    if let left = sides.at(0) {
        left.scale_x = 0.5
        left.scale_y = 1.0
        left.pos_x = -0.25
        left.pos_y = 0.0
        left.anchor_x = 0.0
        left.anchor_y = 0.5
    }
    if let right = sides.at(1) {
        right.scale_x = 0.5
        right.scale_y = 1.0
        right.pos_x = 0.25
        right.pos_y = 0.0
        right.anchor_x = 1.0
        right.anchor_y = 0.5
    }
    redraw(p)
}

/// Gives each of the two angles back the whole frame, where it still sits on its side: one the
/// person has since placed elsewhere is left as they put it.
action unplace_two_angles(p: Project, at: Float) (
    icon: .undo_2,
    label: "Unplace the angles",
    did: "unplaced the angles",
) {
    require cut_sides(p, at).any(c -> on_side(c)) "Neither picture sits beside the other there"
    for c in cut_sides(p, at).filter(x -> on_side(x) and not x.track.locked) {
        c.scale_x = 1.0
        c.scale_y = 1.0
        c.pos_x = 0.0
        c.pos_y = 0.0
        c.anchor_x = 0.5
        c.anchor_y = 0.5
    }
    redraw(p)
}

/// Deletes the clips, and the sound linked to them with them.
destructive action remove_clips(p: Project, cs: List<Clip>) (
    icon: .trash_2,
    label: "Delete the clips",
    did: "deleted the clip",
) {
    let going = with_links(p, cs)
    if going.any(c -> c.track.locked) {
        trouble(p, "The track is locked")
        return
    }
    for c in going {
        p.clips.remove(c)
    }
    redraw(p)
}

/// Deletes the clips and closes the gap each leaves behind it on its track.
destructive action ripple_delete(p: Project, cs: List<Clip>) (
    icon: .scissors,
    label: "Close the gap",
    did: "deleted a clip and closed the gap",
) {
    if cs.any(c -> c.track.locked) {
        trouble(p, "The track is locked")
        return
    }
    for c in cs.sort_by(x -> 0.0 - x.start) {
        let gap = shown(c)
        let after = p.clips
            .filter(x -> x.track == c.track and x.start >= clip_end(c))
            .sort_by(x -> x.start)
        p.clips.remove(c)
        for x in after {
            x.start = (x.start - gap).max(0.0)
        }
    }
    redraw(p)
}

/// Slips the clips along the timeline by frames.
action nudge(p: Project, cs: List<Clip>, frames: Int) (did: "nudged a clip") {
    moved(p, cs, frames.to_float() / p.fps)
}

/// Trims the start of each clip the playhead stands in to the playhead.
action trim_start(p: Project, cs: List<Clip>, at: Float) (
    icon: .align_left,
    label: "Trim the start to the playhead",
    did: "trimmed the start of a clip",
) {
    for c in cs.filter(x -> x.start < at and clip_end(x) > at and not x.track.locked) {
        let gained = snap_time(p, at) - c.start
        c.in_point = (c.in_point + gained * rate(c)).min(c.out_point - smallest() * rate(c))
        c.start = snap_time(p, at)
    }
    redraw(p)
}

/// Trims the end of each clip the playhead stands in to the playhead.
action trim_end(p: Project, cs: List<Clip>, at: Float) (
    icon: .align_right,
    label: "Trim the end to the playhead",
    did: "trimmed the end of a clip",
) {
    for c in cs.filter(x -> x.start < at and clip_end(x) > at and not x.track.locked) {
        let lost = clip_end(c) - snap_time(p, at)
        c.out_point = (c.out_point - lost * rate(c)).max(c.in_point + smallest() * rate(c))
    }
    redraw(p)
}

/// What a copy of the clips puts on the clipboard.
fn copied(p: Project, cs: List<Clip>) -> Copied {
    Copied(
        kind: copied_kind(),
        clips: cs
            .sort_by(c -> c.start)
            .map(
                c -> json.encode(
                    CopiedClip(
                        clip: saved_clip(p, c),
                        media: c.media.id(),
                        path: c.media.path,
                        track: c.track.id(),
                        form: form_name(c.track.form),
                    ),
                ),
            ),
    )
}

/// What marks the clipboard's text as clips of this app.
fn copied_kind() -> Text {
    "so.tilo.video-editor/clips"
}

/// Puts the clips, with their looks, keys and effects, on the person's clipboard.
action copy_clips(p: Project, cs: List<Clip>) uses clipboard (icon: .copy, label: "Copy") {
    if cs.is_empty() {
        return
    }
    clipboard.copy(json.encode(copied(p, cs)))
}

/// Puts the clips on the person's clipboard and takes them out of the cut.
destructive action cut_clips(p: Project, cs: List<Clip>) uses clipboard (
    icon: .scissors,
    label: "Cut",
) {
    if cs.is_empty() {
        return
    }
    if cs.any(c -> c.track.locked) {
        trouble(p, "The track is locked")
        return
    }
    clipboard.copy(json.encode(copied(p, cs)))
    remove_clips(p, cs)
}

/// The track a pasted clip goes on: the one it came from while it is in this cut and open, else
/// the first open one of its form, else a new one.
action paste_track(p: Project, track: Text, form_named: Text) -> Track {
    if let t = p.tracks.find(t -> t.id() == track and not t.locked) {
        return t
    }
    let form = form_of(form_named)
    if let t = p.tracks.find(t -> t.form == form and not t.locked) {
        return t
    }
    add_track(p, form)
}

/// Places copied clips from `at`, the earliest there and the rest keeping their distance from
/// it; clips linked to each other stay linked, to each other alone.
action paste_clips(p: Project, at: Float) -> List<Text> uses clipboard (
    icon: .clipboard_paste,
    label: "Paste",
    did: "pasted a clip",
) {
    let text = clipboard.paste() ?? ""
    let copy = match json.decode<Copied>(text) {
        .ok(copy) => copy,
        .err(_) => {
            trouble(p, "The clipboard holds no clips")
            return []
        }
    }
    if copy.kind != copied_kind() {
        trouble(p, "The clipboard holds no clips")
        return []
    }
    let came: List<CopiedClip> = copy.clips.flat_map(
        t -> match json.decode<CopiedClip>(t) {
            .ok(c) => [c],
            .err(_) => [],
        },
    )
    let base = came.map(c -> c.clip.start).sort_by(t -> t).first() ?? 0.0
    let fresh = "{p.clips.len()}"
    let made: List<Text> = []
    for one in came {
        let media = p.media.find(m -> m.id() == one.media)
            ?? p.media.find(m -> one.path != "" and m.path == one.path)
        if let media = media {
            let track = paste_track(p, one.track, one.form)
            let length = shown_saved(one.clip)
            let start = free_at(
                p,
                track,
                snap_time(p, (at + one.clip.start - base).max(0.0)),
                length,
            )
            let link = if one.clip.link == "" { "" } else { "{one.clip.link}~{fresh}" }
            if let made_clip = restore_clip(p, json.encode(one.clip), track, media, start, link) {
                made = [made, [made_clip.id()]].flat_map(x -> x)
            }
        } else {
            trouble(p, "A copied clip's source is not in this cut")
        }
    }
    redraw(p)
    made
}

/// How long a kept clip runs on the timeline.
fn shown_saved(c: SavedClip) -> Float {
    (c.out_point - c.in_point).max(0.0) / c.speed_rate.max(0.01)
}

/// Puts a copy of the clips right after them, on the same tracks.
action duplicate_clips(p: Project, cs: List<Clip>) -> List<Text> (
    icon: .copy,
    label: "Duplicate",
    did: "duplicated a clip",
) {
    if cs.is_empty() {
        return []
    }
    let lo = cs.map(c -> c.start).sort_by(t -> t).first() ?? 0.0
    let hi = cs.map(c -> clip_end(c)).sort_by(t -> 0.0 - t).first() ?? 0.0
    let offset = (hi - lo).max(smallest())
    let fresh = "{p.clips.len()}"
    let made: List<Text> = []
    for c in cs.sort_by(x -> x.start) {
        let link = if c.link == "" { "" } else { "{c.link}~{fresh}" }
        let start = free_at(p, c.track, snap_time(p, c.start + offset), shown(c))
        if let made_clip = restore_clip(
                p,
                json.encode(saved_clip(p, c)),
                c.track,
                c.media,
                start,
                link,
            ) {
            made = [made, [made_clip.id()]].flat_map(x -> x)
        }
    }
    redraw(p)
    made
}

/// Where the playhead goes from `at` to the next marked instant: a marker, or a clip's edge.
fn next_mark(p: Project, at: Float) -> Float {
    let marks = [p.markers.map(k -> k.t), p.clips.map(c -> c.start), p.clips.map(c -> clip_end(c))]
        .flat_map(x -> x)
        .filter(t -> t > at + 0.0001)
        .sort_by(t -> t)
    marks.first() ?? at
}

/// Where the playhead goes from `at` to the marked instant before it.
fn previous_mark(p: Project, at: Float) -> Float {
    let marks = [p.markers.map(k -> k.t), p.clips.map(c -> c.start), p.clips.map(c -> clip_end(c))]
        .flat_map(x -> x)
        .filter(t -> t < at - 0.0001)
        .sort_by(t -> 0.0 - t)
    marks.first() ?? 0.0
}

/// The time a typed timecode names: seconds (`12.5`), minutes and seconds (`1:02.5`), or hours,
/// minutes, seconds and frames (`0:01:02:12`); `at` when it names none.
fn timecode(p: Project, typed: Text, at: Float) -> Float {
    let parts = typed.trim().split(":").map(x -> x.trim().to_float() ?? -1.0)
    if parts.is_empty() or parts.any(x -> x < 0.0) {
        return at
    }
    let n = parts.len()
    let a = parts.at(0) ?? 0.0
    let b = parts.at(1) ?? 0.0
    let c = parts.at(2) ?? 0.0
    let d = parts.at(3) ?? 0.0
    if n == 1 {
        a
    } else if n == 2 {
        a * 60.0 + b
    } else if n == 3 {
        a * 3600.0 + b * 60.0 + c
    } else {
        a * 3600.0 + b * 60.0 + c + d / p.fps.max(1.0)
    }
}

/// The selection after a press on the clip `owner` (empty for none): the clip alone, or with Shift
/// the selection and the clip, or with the command key the selection with the clip toggled.
fn picked(pressed: host.Press, owner: Text, selected: List<Text>) -> List<Text> {
    if pressed.command {
        if selected.contains(owner) {
            selected.filter(x -> x != owner)
        } else { [selected, [owner]].flat_map(x -> x) }
    } else if pressed.shift {
        if selected.contains(owner) { selected } else { [selected, [owner]].flat_map(x -> x) }
    } else { [owner] }
}

/// The selection after a drag of `grabbed` ended: unchanged when the drag moved nothing or moved
/// a chosen clip, else that clip alone.
fn after_drag(selected: List<Text>, grabbed: Text, moved: Bool) -> List<Text> {
    if grabbed == "" or not moved or selected.contains(grabbed) { selected } else { [grabbed] }
}

/// Sets the rate a clip plays at: 2 twice as fast and half as long, 0.5 in slow motion.
action set_speed(c: Clip, speed: Float) (did: "set a clip's speed") {
    set_look(c, .speed, speed)
}

action normal_speed(c: Clip) (did: "reset a clip's speed") {
    c.speed_rate = 1.0
    c.reverse = false
    redraw_clip(c)
}

/// One look of a clip that the inspector sets with a slider: the clip's own picture and sound,
/// which the preview draws again as the person changes it.
enum Look {
    opacity
    volume
    pan
    speed
    fade_in
    fade_out
    brightness
    contrast
    saturation
    exposure
    temperature
    tint
    highlights
    shadows
    vignette
    scale_x
    scale_y
    pos_x
    pos_y
    rotation
    crop_left
    crop_right
    crop_top
    crop_bottom
    corner_radius
    shadow_opacity
    border_width
    key_tolerance
    key_softness
    key_spill
    mask_x
    mask_y
    mask_w
    mask_h
    mask_rotation
    mask_feather
    transition_duration
}

/// Sets one look of the clip, and draws the frame the preview shows again, so an edit is seen
/// as it is made rather than at the next move of the playhead.
action set_look(c: Clip, look: Look, value: Float) (did: "changed a clip's look") {
    match look {
        .opacity => {
            c.opacity = value.clamp(0.0, 1.0)
        }
        .volume => {
            c.volume = value.clamp(0.0, 2.0)
        }
        .pan => {
            c.pan = value.clamp(-1.0, 1.0)
        }
        .speed => {
            c.speed_rate = value.clamp(0.05, 20.0)
        }
        .fade_in => {
            c.fade_in = value.max(0.0)
        }
        .fade_out => {
            c.fade_out = value.max(0.0)
        }
        .brightness => {
            c.brightness = value.clamp(0.0, 1.0)
        }
        .contrast => {
            c.contrast = value.clamp(0.0, 1.0)
        }
        .saturation => {
            c.saturation = value.clamp(0.0, 1.0)
        }
        .exposure => {
            c.exposure = value.clamp(0.0, 1.0)
        }
        .temperature => {
            c.temperature = value.clamp(0.0, 1.0)
        }
        .tint => {
            c.tint = value.clamp(0.0, 1.0)
        }
        .highlights => {
            c.highlights = value.clamp(0.0, 1.0)
        }
        .shadows => {
            c.shadows = value.clamp(0.0, 1.0)
        }
        .vignette => {
            c.vignette = value.clamp(0.0, 1.0)
        }
        .scale_x => {
            c.scale_x = value.clamp(0.05, 3.0)
        }
        .scale_y => {
            c.scale_y = value.clamp(0.05, 3.0)
        }
        .pos_x => {
            c.pos_x = value.clamp(-1.0, 1.0)
        }
        .pos_y => {
            c.pos_y = value.clamp(-1.0, 1.0)
        }
        .rotation => {
            c.rotation = value.clamp(-180.0, 180.0)
        }
        .crop_left => {
            c.crop_left = value.clamp(0.0, 0.95)
        }
        .crop_right => {
            c.crop_right = value.clamp(0.0, 0.95)
        }
        .crop_top => {
            c.crop_top = value.clamp(0.0, 0.95)
        }
        .crop_bottom => {
            c.crop_bottom = value.clamp(0.0, 0.95)
        }
        .corner_radius => {
            c.corner_radius = value.clamp(0.0, 0.5)
        }
        .shadow_opacity => {
            c.shadow_opacity = value.clamp(0.0, 1.0)
        }
        .border_width => {
            c.border_width = value.clamp(0.0, 0.02)
        }
        .key_tolerance => {
            c.key_tolerance = value.clamp(0.0, 1.0)
        }
        .key_softness => {
            c.key_softness = value.clamp(0.0, 1.0)
        }
        .key_spill => {
            c.key_spill = value.clamp(0.0, 1.0)
        }
        .mask_x => {
            c.mask_x = value.clamp(-1.0, 1.0)
        }
        .mask_y => {
            c.mask_y = value.clamp(-1.0, 1.0)
        }
        .mask_w => {
            c.mask_w = value.clamp(0.01, 2.0)
        }
        .mask_h => {
            c.mask_h = value.clamp(0.01, 2.0)
        }
        .mask_rotation => {
            c.mask_rotation = value.clamp(-180.0, 180.0)
        }
        .mask_feather => {
            c.mask_feather = value.clamp(0.0, 1.0)
        }
        .transition_duration => {
            c.transition_duration = value.clamp(0.0, 10.0)
        }
    }
    redraw_clip(c)
}

/// Applies a colour-grading look preset (`neutral`, `film`, `bauhaus`, `warm`, `cool`, `monochrome`).
action apply_look_preset(c: Clip, preset: Text) (did: "applied a colour look preset") {
    c.brightness = 0.5
    c.contrast = 0.5
    c.saturation = 0.5
    c.exposure = 0.5
    c.temperature = 0.5
    c.tint = 0.5
    c.highlights = 0.5
    c.shadows = 0.5
    c.vignette = 0.0
    c.curve_master = []
    if preset == "film" {
        c.contrast = 0.58
        c.saturation = 0.44
        c.temperature = 0.58
        c.shadows = 0.56
        c.highlights = 0.45
        c.vignette = 0.25
        c.curve_master = [0.0, 0.04, 0.25, 0.22, 0.75, 0.78, 1.0, 0.96]
    } else if preset == "bauhaus" {
        c.contrast = 0.68
        c.saturation = 0.64
        c.highlights = 0.58
        c.shadows = 0.42
        c.exposure = 0.53
    } else if preset == "warm" {
        c.temperature = 0.72
        c.tint = 0.53
        c.saturation = 0.56
        c.shadows = 0.55
    } else if preset == "cool" {
        c.temperature = 0.28
        c.tint = 0.46
        c.contrast = 0.56
        c.highlights = 0.54
    } else if preset == "monochrome" {
        c.saturation = 0.0
        c.contrast = 0.65
        c.highlights = 0.56
        c.shadows = 0.44
        c.vignette = 0.18
    }
    redraw_clip(c)
}

/// Applies a motion-design animation preset (`pop_in`, `slide_in`, `zoom_in`, `fade`, `ken_burns`, `wipe`, `lower_third`, `window_reveal`, `window_focus`, `title_rise`, `card_stack`, `clear`).
action apply_animation_preset(c: Clip, preset: Text) (did: "applied an animation preset") {
    let dur = shown(c).max(0.5)
    let intro = (dur * 0.28).clamp(0.25, 0.8)
    for k in c.keys.map(x -> x) {
        c.keys.remove(k)
    }
    if preset == "pop_in" {
        c.keys.insert(Key(param: "scale_x", t: 0.0, v: 0.72, interp: "spring"))
        c.keys.insert(Key(param: "scale_x", t: intro, v: 1.0, interp: "linear"))
        c.keys.insert(Key(param: "scale_y", t: 0.0, v: 0.72, interp: "spring"))
        c.keys.insert(Key(param: "scale_y", t: intro, v: 1.0, interp: "linear"))
        c.keys.insert(Key(param: "opacity", t: 0.0, v: 0.0, interp: "ease_out"))
        c.keys.insert(Key(param: "opacity", t: intro * 0.65, v: 1.0, interp: "linear"))
    } else if preset == "slide_in" {
        c.keys.insert(Key(param: "pos_x", t: 0.0, v: -0.35, interp: "ease_out_expo"))
        c.keys.insert(Key(param: "pos_x", t: intro, v: 0.0, interp: "linear"))
        c.keys.insert(Key(param: "opacity", t: 0.0, v: 0.0, interp: "ease_out"))
        c.keys.insert(Key(param: "opacity", t: intro * 0.7, v: 1.0, interp: "linear"))
    } else if preset == "zoom_in" {
        c.keys.insert(Key(param: "scale_x", t: 0.0, v: 1.0, interp: "ease_out"))
        c.keys.insert(Key(param: "scale_x", t: dur, v: 1.24, interp: "linear"))
        c.keys.insert(Key(param: "scale_y", t: 0.0, v: 1.0, interp: "ease_out"))
        c.keys.insert(Key(param: "scale_y", t: dur, v: 1.24, interp: "linear"))
    } else if preset == "fade" {
        c.keys.insert(Key(param: "opacity", t: 0.0, v: 0.0, interp: "ease"))
        c.keys.insert(Key(param: "opacity", t: intro, v: 1.0, interp: "linear"))
        c.keys.insert(Key(param: "opacity", t: (dur - intro).max(intro), v: 1.0, interp: "ease"))
        c.keys.insert(Key(param: "opacity", t: dur, v: 0.0, interp: "linear"))
    } else if preset == "ken_burns" {
        c.keys.insert(Key(param: "scale_x", t: 0.0, v: 1.0, interp: "linear"))
        c.keys.insert(Key(param: "scale_x", t: dur, v: 1.15, interp: "linear"))
        c.keys.insert(Key(param: "scale_y", t: 0.0, v: 1.0, interp: "linear"))
        c.keys.insert(Key(param: "scale_y", t: dur, v: 1.15, interp: "linear"))
        c.keys.insert(Key(param: "pos_x", t: 0.0, v: -0.03, interp: "linear"))
        c.keys.insert(Key(param: "pos_x", t: dur, v: 0.03, interp: "linear"))
        c.keys.insert(Key(param: "pos_y", t: 0.0, v: -0.02, interp: "linear"))
        c.keys.insert(Key(param: "pos_y", t: dur, v: 0.02, interp: "linear"))
    } else if preset == "wipe" {
        c.mask_shape = "rect"
        c.mask_feather = 0.04
        c.mask_h = 1.2
        c.keys.insert(Key(param: "mask_w", t: 0.0, v: 0.01, interp: "cubic_bezier"))
        c.keys.insert(Key(param: "mask_w", t: intro, v: 1.2, interp: "linear"))
        c.keys.insert(Key(param: "mask_x", t: 0.0, v: -0.5, interp: "cubic_bezier"))
        c.keys.insert(Key(param: "mask_x", t: intro, v: 0.0, interp: "linear"))
    } else if preset == "lower_third" {
        c.corner_radius = 0.025
        c.shadow_opacity = 0.45
        c.keys.insert(Key(param: "pos_y", t: 0.0, v: 0.46, interp: "spring"))
        c.keys.insert(Key(param: "pos_y", t: intro, v: 0.3, interp: "linear"))
        c.keys.insert(Key(param: "opacity", t: 0.0, v: 0.0, interp: "ease_out"))
        c.keys.insert(Key(param: "opacity", t: intro * 0.7, v: 1.0, interp: "linear"))
    } else if preset == "window_reveal" {
        c.corner_radius = 0.026
        c.shadow_opacity = 0.58
        c.keys.insert(Key(param: "scale_x", t: 0.0, v: 0.72, interp: "spring"))
        c.keys.insert(Key(param: "scale_x", t: intro, v: 0.78, interp: "linear"))
        c.keys.insert(Key(param: "scale_y", t: 0.0, v: 0.72, interp: "spring"))
        c.keys.insert(Key(param: "scale_y", t: intro, v: 0.78, interp: "linear"))
        c.keys.insert(Key(param: "pos_y", t: 0.0, v: 0.14, interp: "ease_out_expo"))
        c.keys.insert(Key(param: "pos_y", t: intro, v: 0.06, interp: "linear"))
        c.keys.insert(Key(param: "opacity", t: 0.0, v: 0.0, interp: "ease_out"))
        c.keys.insert(Key(param: "opacity", t: intro * 0.55, v: 1.0, interp: "linear"))
    } else if preset == "window_focus" {
        c.corner_radius = 0.024
        c.shadow_opacity = 0.56
        c.keys.insert(Key(param: "scale_x", t: 0.0, v: 0.76, interp: "ease_out_expo"))
        c.keys.insert(Key(param: "scale_x", t: dur, v: 0.83, interp: "linear"))
        c.keys.insert(Key(param: "scale_y", t: 0.0, v: 0.76, interp: "ease_out_expo"))
        c.keys.insert(Key(param: "scale_y", t: dur, v: 0.83, interp: "linear"))
        c.keys.insert(Key(param: "pos_y", t: 0.0, v: 0.08, interp: "ease_out_expo"))
        c.keys.insert(Key(param: "pos_y", t: dur, v: 0.05, interp: "linear"))
    } else if preset == "title_rise" {
        let outro = (dur - intro * 0.7).max(intro)
        c.keys.insert(Key(param: "pos_y", t: 0.0, v: c.pos_y + 0.045, interp: "ease_out_expo"))
        c.keys.insert(Key(param: "pos_y", t: intro, v: c.pos_y, interp: "linear"))
        c.keys.insert(Key(param: "opacity", t: 0.0, v: 0.0, interp: "ease_out"))
        c.keys.insert(Key(param: "opacity", t: intro * 0.55, v: 1.0, interp: "linear"))
        c.keys.insert(Key(param: "opacity", t: outro, v: 1.0, interp: "ease_in"))
        c.keys.insert(Key(param: "opacity", t: dur, v: 0.0, interp: "linear"))
    } else if preset == "card_stack" {
        c.corner_radius = 0.026
        c.shadow_opacity = 0.54
        c.keys.insert(Key(param: "pos_x", t: 0.0, v: 0.14, interp: "ease_out_expo"))
        c.keys.insert(Key(param: "pos_x", t: intro, v: 0.0, interp: "linear"))
        c.keys.insert(Key(param: "pos_y", t: 0.0, v: 0.06, interp: "linear"))
        c.keys.insert(Key(param: "scale_x", t: 0.0, v: 0.74, interp: "spring"))
        c.keys.insert(Key(param: "scale_x", t: intro, v: 0.78, interp: "linear"))
        c.keys.insert(Key(param: "scale_y", t: 0.0, v: 0.74, interp: "spring"))
        c.keys.insert(Key(param: "scale_y", t: intro, v: 0.78, interp: "linear"))
        c.keys.insert(Key(param: "opacity", t: 0.0, v: 0.0, interp: "ease_out"))
        c.keys.insert(Key(param: "opacity", t: intro * 0.55, v: 1.0, interp: "linear"))
    } else if preset == "hero_3d" {
        c.corner_radius = 0.026
        c.shadow_opacity = 0.62
        c.border_width = 0.0025
        c.keys.insert(Key(param: "tilt_x", t: 0.0, v: 18.0, interp: "ease_out_expo"))
        c.keys.insert(Key(param: "tilt_x", t: intro * 1.4, v: 5.0, interp: "ease_in_out"))
        c.keys.insert(Key(param: "tilt_x", t: dur, v: 2.0, interp: "linear"))
        c.keys.insert(Key(param: "tilt_y", t: 0.0, v: -20.0, interp: "ease_out_expo"))
        c.keys.insert(Key(param: "tilt_y", t: intro * 1.4, v: -6.0, interp: "ease_in_out"))
        c.keys.insert(Key(param: "tilt_y", t: dur, v: 6.0, interp: "linear"))
        c.keys.insert(Key(param: "scale_x", t: 0.0, v: 0.68, interp: "spring"))
        c.keys.insert(Key(param: "scale_x", t: intro, v: 0.82, interp: "linear"))
        c.keys.insert(Key(param: "scale_y", t: 0.0, v: 0.68, interp: "spring"))
        c.keys.insert(Key(param: "scale_y", t: intro, v: 0.82, interp: "linear"))
        c.keys.insert(Key(param: "pos_y", t: 0.0, v: 0.14, interp: "ease_out_expo"))
        c.keys.insert(Key(param: "pos_y", t: intro, v: 0.05, interp: "linear"))
        c.keys.insert(Key(param: "opacity", t: 0.0, v: 0.0, interp: "ease_out"))
        c.keys.insert(Key(param: "opacity", t: intro * 0.5, v: 1.0, interp: "linear"))
    }
    redraw_clip(c)
}

/// Inserts a 2-second freeze-frame hold at `at`, shifting later clips on the same track right.
action freeze_frame(p: Project, c: Clip, at: Float) (
    icon: .pause,
    label: "Freeze frame",
    did: "inserted a freeze frame",
) {
    let t = at.clamp(c.start, clip_end(c))
    let src_t = c.in_point + (t - c.start) * rate(c)
    let hold_len = 2.0
    for later in p.clips.filter(
        x -> x.track.id() == c.track.id() and x.start >= clip_end(c) - 0.001,
    ) {
        let next_start = later.start + hold_len
        shifted(p, later, next_start)
    }
    p.clips.insert(
        Clip(
            name: "{c.name} (Freeze)",
            track: c.track,
            media: c.media,
            start: clip_end(c),
            in_point: src_t,
            out_point: (src_t + 0.1).min(c.media.duration.max(src_t + 0.1)),
            opacity: c.opacity,
            volume: 0.0,
            speed_rate: 0.05,
            palette: c.palette,
            brightness: c.brightness,
            contrast: c.contrast,
            saturation: c.saturation,
            exposure: c.exposure,
            temperature: c.temperature,
            tint: c.tint,
            highlights: c.highlights,
            shadows: c.shadows,
            vignette: c.vignette,
            scale_x: c.scale_x,
            scale_y: c.scale_y,
            pos_x: c.pos_x,
            pos_y: c.pos_y,
            rotation: c.rotation,
            anchor_x: c.anchor_x,
            anchor_y: c.anchor_y,
            corner_radius: c.corner_radius,
            shadow_opacity: c.shadow_opacity,
            border_width: c.border_width,
        ),
    )
    redraw(p)
}

/// Ripple-trims a clip's end to `at` and shifts later clips on the same track.
action ripple_trim_end(p: Project, c: Clip, at: Float) (did: "ripple-trimmed a clip") {
    let old_end = clip_end(c)
    let new_end = at.max(c.start + smallest())
    let delta = new_end - old_end
    if delta.abs() < 0.001 {
        return
    }
    let next_out = (c.in_point + (new_end - c.start) * rate(c))
        .clamp(c.in_point + smallest(), c.media.duration.max(c.in_point + smallest()))
    c.out_point = next_out
    let applied = clip_end(c) - old_end
    for later in p.clips.filter(
        x -> x.id() != c.id() and x.track.id() == c.track.id() and x.start >= old_end - 0.01,
    ) {
        shifted(p, later, (later.start + applied).max(0.0))
    }
    redraw(p)
}

/// Roll-trims the edit point between `c` and the abutting clip immediately after it.
action roll_trim_at(p: Project, c: Clip, at: Float) (did: "roll-trimmed an edit point") {
    let cut = clip_end(c)
    let next = p.clips.find(
        x -> x.id() != c.id() and x.track.id() == c.track.id() and (x.start - cut).abs() <= 0.05,
    )
    let new_cut = at.max(c.start + smallest())
    let delta = new_cut - cut
    if delta.abs() < 0.001 {
        return
    }
    c.out_point = (c.out_point + delta * rate(c))
        .clamp(c.in_point + smallest(), c.media.duration.max(c.out_point))
    if let n = next {
        let max_start = clip_end(n) - smallest()
        let clamped_start = new_cut.clamp(0.0, max_start)
        let moved = clamped_start - n.start
        n.start = clamped_start
        n.in_point = (n.in_point + moved * rate(n)).clamp(0.0, (n.out_point - smallest()).max(0.0))
    }
    redraw(p)
}

/// Slips a clip's source window by `by` seconds without changing its timeline position or duration.
action slip_clip(p: Project, c: Clip, by: Float) (did: "slipped a clip") {
    let span = c.out_point - c.in_point
    let max_in = (c.media.duration - span).max(0.0)
    let next_in = (c.in_point + by).clamp(0.0, max_in)
    c.in_point = next_in
    c.out_point = next_in + span
    redraw(p)
}

/// Moves the point a clip's scaling and turning go around: a corner, an edge or the middle,
/// which is where a picture is pinned when it is made half the frame, turned or grown.
action set_anchor(c: Clip, x: Float, y: Float) (did: "moved a clip's anchor") {
    c.anchor_x = x.clamp(0.0, 1.0)
    c.anchor_y = y.clamp(0.0, 1.0)
    redraw_clip(c)
}

/// The points of one channel's tone curve, as the editor shows them: the straight line when the
/// channel has none, so the ends of the curve are always there to hold.
fn curve_points(c: Clip, channel: Text) -> List<Float> {
    let held = if channel == "red" {
        c.curve_red
    } else if channel == "green" {
        c.curve_green
    } else if channel == "blue" { c.curve_blue } else { c.curve_master }
    if held.is_empty() { [0.0, 0.0, 1.0, 1.0] } else { held }
}

/// Sets one channel's tone curve from the points a person shaped, applied to the picture at
/// once.
action set_curve(c: Clip, channel: Text, points: List<Float>) (did: "changed a curve") {
    if channel == "red" {
        c.curve_red = points
    } else if channel == "green" {
        c.curve_green = points
    } else if channel == "blue" {
        c.curve_blue = points
    } else {
        c.curve_master = points
    }
    redraw_clip(c)
}

/// Puts one channel's curve back to the straight line: the picture as the grade alone leaves it.
action reset_curve(c: Clip, channel: Text) (did: "reset a curve") {
    set_curve(c, channel, [])
}

/// How much of the curve the picture takes: 0 bypasses it entirely, 1 is the curve as drawn.
action set_curve_mix(c: Clip, mix: Float) {
    c.curve_mix = mix.clamp(0.0, 1.0)
    redraw_clip(c)
}

/// Sets which shape limits where a clip shows: `off`, `rect` or `ellipse`.
action set_mask(c: Clip, shape: Text) (did: "changed a clip's mask") {
    require shape == "off" or shape == "rect" or shape == "ellipse" "{shape} is not a mask shape"
    c.mask_shape = if shape == "off" { "" } else { shape }
    redraw_clip(c)
}

/// Whether the clip shows its picture plain as it comes: no crop, no scaling, no turn, no move.
fn plain_frame(c: Clip) -> Bool {
    c.scale_x == 1.0
        and c.scale_y == 1.0
        and c.pos_x == 0.0
        and c.pos_y == 0.0
        and c.rotation == 0.0
        and c.crop_left == 0.0
        and c.crop_right == 0.0
        and c.crop_top == 0.0
        and c.crop_bottom == 0.0
        and c.corner_radius == 0.0
        and c.shadow_opacity == 0.0
        and c.border_width == 0.0
}

/// Fills the frame with the picture as it comes: every crop, scaling, turn and move taken
/// back, so the source's own aspect-fit fills as much of the frame as it can.
action fill_frame(c: Clip) (icon: .maximize, label: "Fill frame") {
    require not plain_frame(c) "The picture already fills the frame"
    c.scale_x = 1.0
    c.scale_y = 1.0
    c.pos_x = 0.0
    c.pos_y = 0.0
    c.rotation = 0.0
    c.anchor_x = 0.5
    c.anchor_y = 0.5
    c.crop_left = 0.0
    c.crop_right = 0.0
    c.crop_top = 0.0
    c.crop_bottom = 0.0
    c.corner_radius = 0.0
    c.shadow_opacity = 0.0
    c.border_width = 0.0
    redraw_clip(c)
}

/// Fits the clip's mask over the picture as the frame shows it: the aspect-fit the source
/// takes, then its crop, its scaling, its turn and its move, so a mask cuts out the picture
/// rather than a box of guessed size.
action fit_mask(c: Clip) (
    icon: .crop,
    label: "Fit it to the picture",
    did: "fitted a clip's mask",
) {
    let frame_aspect = match cut_of_clip(c) {
        .some(p) => p.width.to_float() / p.height.to_float().max(1.0),
        .none => 1.0,
    }
    let source_aspect = c.media.width.to_float() / c.media.height.to_float().max(1.0)
    // The aspect-fit occupancy the picture takes at rest, as the compositor places it.
    let across = 1.0
    let up = 1.0
    if source_aspect > frame_aspect {
        up = frame_aspect / source_aspect.max(0.0001)
    } else {
        across = source_aspect / frame_aspect.max(0.0001)
    }
    let left = c.crop_left.clamp(0.0, 1.0)
    let top = c.crop_top.clamp(0.0, 1.0)
    let right = (1.0 - c.crop_right).clamp(0.0, 1.0)
    let bottom = (1.0 - c.crop_bottom).clamp(0.0, 1.0)
    c.mask_x = c.pos_x
    c.mask_y = c.pos_y
    c.mask_w = (across * c.scale_x.abs() * (right - left).max(0.0001)).clamp(0.02, 4.0)
    c.mask_h = (up * c.scale_y.abs() * (bottom - top).max(0.0001)).clamp(0.02, 4.0)
    c.mask_rotation = c.rotation
    redraw_clip(c)
}

/// Keeps the inside of the clip's mask, or the outside of it.
action invert_mask(c: Clip, invert: Bool) (did: "inverted a clip's mask") {
    c.mask_invert = invert
    redraw_clip(c)
}

/// Sets the incoming transition and how long it runs.
action set_transition(c: Clip, transition: Text, seconds: Float) (did: "set a transition") {
    c.transition = transition
    c.transition_duration = seconds
    redraw_clip(c)
}

/// Plays the clip's source backwards, or forwards again, and draws the frame it holds now.
action set_reverse(c: Clip, reverse: Bool) (did: "reversed a clip") {
    c.reverse = reverse
    redraw_clip(c)
}

/// One style of a title's lines, drawn again as it changes.
action set_title_style(m: Media, bold: Bool, italic: Bool) (did: "restyled a title") {
    m.bold = bold
    m.italic = italic
    redraw_media(m)
}

/// The family a title's words are set in, drawn again as it changes. The system's own sans
/// is an empty family, which a box with no faces installed can still honour.
action set_font(m: Media, family: Text) (did: "changed a title's font") {
    m.font = family
    redraw_media(m)
}

/// What a title's font picker shows for the family in force.
fn font_words(m: Media) -> Text {
    if m.font == "" { std.say("System sans") } else { m.font }
}

/// One track's level, where the sound of everything on it sits in the mix.
action set_track_gain(t: Track, db: Float) (did: "changed a track's level") {
    t.gain_db = db.clamp(-60.0, 12.0)
    if let p = cut_of_track(t) { forgot_mix(p) }
}

/// Where a track's sound sits across the stereo field: -1 hard left, 1 hard right.
action set_track_pan(t: Track, pan: Float) (did: "changed a track's pan") {
    t.pan = pan.clamp(-1.0, 1.0)
    if let p = cut_of_track(t) { forgot_mix(p) }
}

action set_track_muted(t: Track, muted: Bool) (did: "muted a track") {
    t.muted = muted
    if let p = cut_of_track(t) { forgot_mix(p) }
}

action set_track_solo(t: Track, solo: Bool) (did: "soloed a track") {
    t.solo = solo
    if let p = cut_of_track(t) { forgot_mix(p) }
}

action set_track_locked(t: Track, locked: Bool) (did: "locked a track") {
    t.locked = locked
}

action set_track_eq(t: Track, preset: Text) (did: "changed a track's EQ preset") {
    t.eq_preset = preset
    if let p = cut_of_track(t) { redraw(p) }
}

action set_track_ducking(t: Track, on: Bool) (did: "toggled track auto-ducking") {
    t.ducking = on
    if let p = cut_of_track(t) { redraw(p) }
}

action set_master_gain(p: Project, db: Float) (did: "changed master bus level") {
    p.master_gain_db = db.clamp(-60.0, 12.0)
    redraw(p)
}

action set_master_limiter(p: Project, on: Bool) (did: "toggled master bus limiter") {
    p.master_limiter = on
    redraw(p)
}

/// Puts a track back at unity and the centre.
action reset_mix(t: Track) (
    icon: .rotate_ccw,
    label: "Reset the level and pan",
    did: "reset a track's level and pan",
) {
    t.gain_db = 0.0
    t.pan = 0.0
    if let p = cut_of_track(t) { forgot_mix(p) }
}

/// Brings every track down by the same number of decibels, keeping the balance between them.
///
/// A mix is a sum, so scaling every layer of it scales the sum: the balance the person set
/// stays where they put it. Moving only the tracks caught over would change that balance and
/// would not even guarantee the sum fits — two tracks at two-thirds each are over without
/// either being over alone. A number that brings nothing down refuses rather than quietly
/// doing nothing.
action trim_tracks(p: Project, db: Float) (
    icon: .volume_2,
    label: "Bring the mix down",
    did: "brought the mix down",
) {
    require db > 0.0 "{db} is not a number of decibels to bring the mix down by"
    for t in p.tracks {
        t.gain_db = (t.gain_db - db).clamp(-60.0, 12.0)
    }
    check_mix(p)
}

/// Asks this device to measure the cut's whole mix, and keeps where it went over full scale so
/// the flag, the way to each place and the trim know what they are talking about.
action check_mix(p: Project) (icon: .activity, label: "Check the mix") {
    match engine.call("mix", json.encode(MixAsk(project: json.encode(shot(p))))) {
        .ok(text) => match json.decode<MixAnswer>(text) {
            .ok(answer) => {
                p.over_db = answer.over_db
                p.clips_at = answer.overs
                p.hot_tracks = answer.tracks
            }
            .err(_) => trouble(p, std.say("The device's measure of the mix could not be read")),
        },
        .err(why) => trouble(p, why),
    }
}

/// Takes what a live play has heard so far: the mix clipping is heard as the cut plays, and the
/// flag and its way there stand from the first place it went over.
action hear_mix(p: Project) {
    if p.live == "" {
        return
    }
    match json.decode<LiveWord>(engine.state(p.live)) {
        .ok(word) => {
            p.over_db = word.over_db
            p.clips_at = word.overs
            p.hot_tracks = word.tracks
        }
        .err(_) => {}
    }
}

/// Forgets a measurement of a mix that has been changed since: what was measured describes a
/// sum that no longer exists.
action forgot_mix(p: Project) {
    p.over_db = 0.0
    p.clips_at = []
    p.hot_tracks = []
}

/// The next place after `at` the measured mix went over, wrapping to the first: pressing again
/// comes back rather than doing nothing.
fn next_clip_point(p: Project, at: Float) -> Float {
    for t in p.clips_at {
        if t > at + 0.001 {
            return t
        }
    }
    p.clips_at.first() ?? at
}

/// How far over full scale the mix was measured, to a tenth of a decibel.
fn over_words(p: Project) -> Text {
    let tenths = (p.over_db * 10.0).round()
    let whole = tenths / 10
    let part = tenths - whole * 10
    if part == 0 { "+{whole} dB" } else { "+{whole}.{part} dB" }
}

/// One look of a title or shape the inspector sets with a slider, drawn again as it changes.
enum TitleLook {
    size
    red
    green
    blue
    alpha
    backdrop
    tracking
    line_height
    plate_padding
    plate_radius
    stroke_width
}

action set_title_look(m: Media, look: TitleLook, value: Float) (did: "restyled a title") {
    match look {
        .size => {
            m.size = value.clamp(0.02, 0.5)
        }
        .red => {
            m.red = value.clamp(0.0, 1.0)
        }
        .green => {
            m.green = value.clamp(0.0, 1.0)
        }
        .blue => {
            m.blue = value.clamp(0.0, 1.0)
        }
        .alpha => {
            m.alpha = value.clamp(0.0, 1.0)
        }
        .backdrop => {
            m.backdrop = value.clamp(0.0, 1.0)
        }
        .tracking => {
            m.tracking = value.clamp(-0.1, 0.3)
        }
        .line_height => {
            m.line_height = value.clamp(0.8, 2.5)
        }
        .plate_padding => {
            m.plate_padding = value.clamp(0.0, 0.12)
        }
        .plate_radius => {
            m.plate_radius = value.clamp(0.0, 0.5)
        }
        .stroke_width => {
            m.stroke_width = value.clamp(0.0, 0.08)
        }
    }
    redraw_media(m)
}

action set_title_weight(m: Media, weight: Int) (did: "changed a title's weight") {
    m.weight = weight
    m.bold = weight >= 600
    redraw_media(m)
}

action set_shape_kind(m: Media, kind: Text) (did: "changed a shape's geometry") {
    m.shape_kind = kind
    redraw_media(m)
}

/// The cut a clip is in, as the editor holds it: the cut whose clips include this one.
fn cut_of_clip(c: Clip) -> Option<Project> {
    let e = root Editor
    e.projects.find(p -> p.clips.any(x -> x.id() == c.id()))
}

/// The cut a track is in, as the editor holds it.
fn cut_of_track(t: Track) -> Option<Project> {
    let e = root Editor
    e.projects.find(p -> p.tracks.any(x -> x.id() == t.id()))
}

/// The cut a source is in, as the editor holds it.
fn cut_of_media(m: Media) -> Option<Project> {
    let e = root Editor
    e.projects.find(p -> p.media.any(x -> x.id() == m.id()))
}

/// Draws the frame the preview last showed again, so an edit made after it is seen at once. A
/// cut whose frame the window never showed draws nothing: there is no place to draw it at.
action redraw(p: Project) {
    // Every edit lands here, and a measurement of the mix describes the cut it was taken
    // from: an edit makes it describe a mix that no longer exists.
    forgot_mix(p)
    if p.live != "" {
        if play_moving(p) {
            refresh_live(p)
            return
        }
        stop_cut(p)
    }
    if p.still_at >= 0.0 { draw_still(p, p.still_at) }
}

action redraw_clip(c: Clip) {
    if let p = cut_of_clip(c) { redraw(p) }
}

action redraw_media(m: Media) {
    if let p = cut_of_media(m) { redraw(p) }
}

/// What a clip's animatable field holds as its constant value.
fn param_value(c: Clip, param: Text) -> Float {
    if param == "volume" {
        c.volume
    } else if param == "pan" {
        c.pan
    } else if param == "brightness" {
        c.brightness
    } else if param == "contrast" {
        c.contrast
    } else if param == "saturation" {
        c.saturation
    } else if param == "exposure" {
        c.exposure
    } else if param == "temperature" {
        c.temperature
    } else if param == "tint" {
        c.tint
    } else if param == "highlights" {
        c.highlights
    } else if param == "shadows" {
        c.shadows
    } else if param == "vignette" {
        c.vignette
    } else if param == "scale_x" {
        c.scale_x
    } else if param == "scale_y" {
        c.scale_y
    } else if param == "pos_x" {
        c.pos_x
    } else if param == "pos_y" {
        c.pos_y
    } else if param == "rotation" {
        c.rotation
    } else if param == "anchor_x" {
        c.anchor_x
    } else if param == "anchor_y" {
        c.anchor_y
    } else if param == "corner_radius" {
        c.corner_radius
    } else if param == "shadow_opacity" {
        c.shadow_opacity
    } else if param == "border_width" {
        c.border_width
    } else if param == "key_tolerance" {
        c.key_tolerance
    } else if param == "key_softness" {
        c.key_softness
    } else if param == "key_spill" {
        c.key_spill
    } else if param == "mask_x" {
        c.mask_x
    } else if param == "mask_y" {
        c.mask_y
    } else if param == "mask_w" {
        c.mask_w
    } else if param == "mask_h" { c.mask_h } else { c.opacity }
}

/// Sets a key of `param` at `at` (timeline seconds), at the value the field holds now: the value
/// a curve changes from, as the inspection shows it.
action key_at(c: Clip, at: Float, param: Text, interp: Text) (did: "set a keyframe") {
    let t = (at - c.start).max(0.0)
    let v = param_value(c, param)
    let near = c.keys.find(x -> x.param == param and (x.t - t).abs() <= 0.02)
    if let held = near {
        held.v = v
        held.interp = interp
        return
    }
    c.keys.insert(Key(param: param, t: t, v: v, interp: interp))
    redraw_clip(c)
}

/// Sets a keyframe of `param` at `at` (timeline seconds) to an explicit `value` and returns it.
action key_to(c: Clip, at: Float, param: Text, value: Float) -> Key (did: "set a keyframe") {
    let t = (at - c.start).max(0.0)
    let near = c.keys.find(x -> x.param == param and (x.t - t).abs() <= 0.02)
    if let held = near {
        held.v = value
        redraw_clip(c)
        return held
    }
    let made = c.keys.insert(Key(param: param, t: t, v: value))
    redraw_clip(c)
    made
}

/// Removes a key.
action unkey(c: Clip, k: Key) (did: "removed a keyframe") {
    c.keys.remove(k)
    redraw_clip(c)
}

/// How a key's curve leaves it.
action set_interp(k: Key, interp: Text) {
    k.interp = interp
}

fn interp_words(name: Text) -> Text {
    if name == "hold" {
        std.say("Hold")
    } else if name == "ease" {
        std.say("Ease")
    } else if name == "ease_in" {
        std.say("Ease in")
    } else if name == "ease_out" {
        std.say("Ease out")
    } else if name == "ease_in_out" {
        std.say("Ease in & out")
    } else if name == "ease_out_expo" {
        std.say("Ease out expo")
    } else if name == "spring" {
        std.say("Spring")
    } else if name == "cubic_bezier" { std.say("Cubic bezier") } else { std.say("Linear") }
}

/// Takes the colour of the cut's frame where the person pointed, as the key that removes it.
action sample_key(p: Project, c: Clip, at: Float, x: Float, y: Float) {
    match engine.call(
        "sample",
        json.encode(
            SampleAsk(
                project: json.encode(shot(p)),
                at: snap_time(p, at),
                x: x.clamp(0.0, 1.0),
                y: y.clamp(0.0, 1.0),
            ),
        ),
    ) {
        .ok(text) => match json.decode<SampleAnswer>(text) {
            .ok(colour) => {
                c.key_red = colour.red
                c.key_green = colour.green
                c.key_blue = colour.blue
                c.key_enabled = true
                p.trouble = ""
            }
            .err(why) => trouble(p, why),
        },
        .err(why) => {
            if not why.contains("is no op") { trouble(p, why) }
        }
    }
}

/// Sets the colour the key removes to one of the usual screens.
action key_colour(c: Clip, red: Float, green: Float, blue: Float) {
    c.key_red = red
    c.key_green = green
    c.key_blue = blue
    c.key_enabled = true
}

/// One frame of a source at `at` seconds in it, kept as a filmstrip picture.
action thumb_frame(c: Clip, at: Float, width: Int, height: Int) -> Text {
    match engine.call(
        "thumb",
        json.encode(ThumbAsk(url: c.media.path, at: at, width: width, height: height)),
    ) {
        .ok(text) => match json.decode<StillAnswer>(text) {
            .ok(answer) => answer.url,
            .err(_) => "",
        },
        .err(_) => "",
    }
}

/// The frame range the clip's filmstrip was drawn for: a trim or a speed change draws it again.
fn strip_span(c: Clip) -> Text {
    "{c.in_point}-{c.out_point}-{c.speed_rate}"
}

/// Draws eight frames of the clip across its own part, kept until a trim asks for them again.
action filmstrip(p: Project, c: Clip) {
    let span = strip_span(c)
    if c.strips_key == span and c.strips.len() == 8 {
        return
    }
    if c.media.path == "" {
        return
    }
    let width = 160
    let height = (width.to_float() * p.height.to_float() / p.width.to_float().max(1.0))
        .round()
        .max(16)
    let inside = c.out_point - c.in_point
    c.strips = [
        thumb_frame(c, c.in_point, width, height),
        thumb_frame(c, c.in_point + inside * 0.125, width, height),
        thumb_frame(c, c.in_point + inside * 0.25, width, height),
        thumb_frame(c, c.in_point + inside * 0.375, width, height),
        thumb_frame(c, c.in_point + inside * 0.5, width, height),
        thumb_frame(c, c.in_point + inside * 0.625, width, height),
        thumb_frame(c, c.in_point + inside * 0.75, width, height),
        thumb_frame(c, c.in_point + inside * 0.875, width, height),
    ]
    c.strips_key = span
}

/// Writes what a mark says.
action note_marker(k: Marker, note: Text) (did: "edited a marker's note") {
    k.note = note
}

/// Renames a mark. A name of nothing is refused: a mark nobody can find in the list is not a
/// marker.
action rename_marker(k: Marker, words: Text) (
    icon: .pencil,
    label: "Rename the mark",
    did: "renamed a marker",
) {
    require words.trim() != "" "A marker needs a name to be found by"
    k.name = words.trim()
}

/// Draws the filmstrip of the first clip whose frames are missing or stale.
action draw_next_strip(p: Project) {
    for c in p.clips.sort_by(one -> one.start) {
        if c.media.form != .audio and c.media.path != "" and c.strips_key != strip_span(c) {
            filmstrip(p, c)
            return
        }
    }
}

/// The timeline shows each clip's frames as they are drawn, one clip a second.
trigger fill_strips(p: Project) every 1s: draw_next_strip(p)

/// Sets where a title's lines sit in its box.
action set_align(m: Media, align: Align) (did: "aligned a title") {
    m.align = align
    redraw_media(m)
}

/// What the title's lines say.
action set_words(m: Media, words: Text) (did: "edited a title's words") {
    m.words = words
    redraw_media(m)
}

/// Adds a title to the bin and places it at `at`.
action add_title(p: Project, words: Text, at: Float) -> Media (
    icon: .pencil,
    did: "added a title",
) {
    let m = p.media.insert(
        Media(
            name: if words == "" { std.say("Title") } else { words },
            form: .title,
            duration: 5.0,
            words: words,
            palette: p.media.len(),
        ),
    )
    let track = p.tracks.find(t -> t.form == .video)
    if let track = track { place(p, m, track, at) }
    m
}

/// Adds a Bauhaus geometric or studio motion-graphics shape to the bin and places it at `at`.
action add_shape(p: Project, shape_kind: Text, at: Float) -> Media (
    icon: .layers,
    did: "added a shape",
) {
    let label = if shape_kind == "circle" {
        std.say("Circle")
    } else if shape_kind == "triangle" {
        std.say("Triangle")
    } else if shape_kind == "pill" {
        std.say("Pill")
    } else if shape_kind == "bar" {
        std.say("Bar")
    } else if shape_kind == "ring" {
        std.say("Ring")
    } else if shape_kind == "backdrop_gradient" {
        std.say("Studio backdrop")
    } else if shape_kind == "backdrop_grid" {
        std.say("Poster grid")
    } else if shape_kind == "glow" {
        std.say("Accent glow")
    } else if shape_kind == "frame" {
        std.say("Border frame")
    } else if shape_kind == "dither_bauhaus" {
        std.say("Bauhaus dither")
    } else if shape_kind == "shader_mesh" {
        std.say("Animated mesh")
    } else if shape_kind == "shader_grid_3d" {
        std.say("3D perspective grid")
    } else if shape_kind == "shader_bauhaus_kinetic" {
        std.say("Kinetic Bauhaus")
    } else if shape_kind == "shader_studio_ember" {
        std.say("Studio ember")
    } else if shape_kind == "shader_editorial_paper" {
        std.say("Editorial paper")
    } else if shape_kind == "shader_calm_wallpaper" {
        std.say("Calm wallpaper")
    } else if shape_kind == "shader_custom_overlay" {
        std.say("Custom overlay")
    } else if shape_kind == "shader_custom" {
        std.say("Custom shader")
    } else if shape_kind == "cursor" {
        std.say("Pointer cursor")
    } else if shape_kind == "cursor_click" {
        std.say("Pointer click")
    } else { std.say("Rectangle") }
    let is_studio = shape_kind == "backdrop_gradient"
        or shape_kind == "backdrop_grid"
        or shape_kind == "dither_bauhaus"
        or shape_kind == "shader_mesh"
        or shape_kind == "shader_grid_3d"
        or shape_kind == "shader_bauhaus_kinetic"
        or shape_kind == "shader_studio_ember"
        or shape_kind == "shader_editorial_paper"
        or shape_kind == "shader_calm_wallpaper"
        or shape_kind == "shader_custom"
        or shape_kind == "shader_custom_overlay"
    let m = p.media.insert(
        Media(
            name: label,
            form: .shape,
            duration: 5.0,
            shape_kind: shape_kind,
            red: if is_studio {
                0.06
            } else if shape_kind == "glow" {
                0.22
            } else if shape_kind == "frame" {
                0.0
            } else if shape_kind == "circle" {
                0.92
            } else if shape_kind == "triangle" { 0.95 } else { 0.16 },
            green: if is_studio {
                0.07
            } else if shape_kind == "glow" {
                0.48
            } else if shape_kind == "frame" {
                0.0
            } else if shape_kind == "circle" {
                0.26
            } else if shape_kind == "triangle" { 0.74 } else { 0.44 },
            blue: if is_studio {
                0.1
            } else if shape_kind == "glow" {
                0.96
            } else if shape_kind == "frame" {
                0.0
            } else if shape_kind == "circle" {
                0.22
            } else if shape_kind == "triangle" { 0.18 } else { 0.92 },
            alpha: if shape_kind == "frame" {
                0.0
            } else if shape_kind == "glow" { 0.45 } else { 1.0 },
            plate_radius: 0.04,
            palette: p.media.len(),
        ),
    )
    let track = p.tracks.find(t -> t.form == .video)
    if let track = track { place(p, m, track, at) }
    m
}

/// Attaches WebGPU Shading Language source to a custom generator or overlay.
action set_shader_wgsl(m: Media, wgsl: Text) (did: "updated custom shader") {
    m.shader_wgsl = wgsl
}

/// Adds a marker at `at`.
action add_marker(p: Project, at: Float) -> Marker (icon: .flag, did: "added a marker") {
    let n = p.markers.len() + 1
    p.markers.insert(Marker(name: std.say("Marker {n}"), t: at))
}

action remove_marker(p: Project, k: Marker) (did: "removed a marker") {
    p.markers.remove(k)
}

action mark_in(p: Project, at: Float) (icon: .arrow_right, label: "Mark in", did: "marked in") {
    p.mark_in = at.max(0.0)
    if p.mark_out >= 0.0 and p.mark_out <= p.mark_in {
        p.mark_out = -1.0
    }
}

action mark_out(p: Project, at: Float) (icon: .arrow_left, label: "Mark out", did: "marked out") {
    p.mark_out = at.max(0.0)
    if p.mark_in >= 0.0 and p.mark_in >= p.mark_out {
        p.mark_in = -1.0
    }
}

action clear_marks(p: Project) (did: "cleared the in and out marks") {
    p.mark_in = -1.0
    p.mark_out = -1.0
}

action set_frame_rate(p: Project, fps: Float) (did: "set the frame rate") {
    p.fps = fps.clamp(1.0, 240.0)
    p.explicit_format = true
    redraw(p)
}

action set_frame_size(p: Project, width: Int, height: Int) (did: "set the frame size") {
    p.width = width.clamp(16, 8192)
    p.height = height.clamp(16, 8192)
    p.explicit_format = true
    redraw(p)
}

/// Applies a common delivery format preset (resolution and frame rate) in one step.
action apply_preset(p: Project, width: Int, height: Int, fps: Float) (
    did: "changed the project format",
) {
    p.width = width.clamp(16, 8192)
    p.height = height.clamp(16, 8192)
    p.fps = fps.clamp(1.0, 240.0)
    p.explicit_format = true
    redraw(p)
}

/// Takes the cut's shape from a source: the frame size and rate it was shot at, so the cut is
/// shown as the source is. The button that does it names the source, so pressing it is never a
/// guess about which of several sources it meant.
action adopt_format(p: Project, m: Media) (did: "matched a source's format") {
    if m.width > 0 and m.height > 0 {
        p.width = m.width
        p.height = m.height
        if m.fps > 0.0 {
            p.fps = m.fps
        }
        p.explicit_format = true
        redraw(p)
    }
}

action add_track(p: Project, form: Form) -> Track (icon: .plus, did: "added a track") {
    let index = p.tracks.filter(t -> t.form == form).len() + 1
    let made = p.tracks.insert(
        Track(name: if form == .audio { "A{index}" } else { "V{index}" }, form: form, index: index),
    )
    redraw(p)
    made
}

action delete_track(p: Project, t: Track) (
    icon: .trash_2,
    label: "Delete the track",
    did: "deleted a track",
) {
    for c in p.clips.filter(x -> x.track == t) {
        p.clips.remove(c)
    }
    p.tracks.remove(t)
    redraw(p)
}

/// Makes two clips one shot's picture and sound: they move and cut together.
action link_clips(p: Project, a: Clip, b: Clip) (did: "linked two clips") {
    let link = a_free_link(p)
    a.link = link
    b.link = link
    a.link_follows = true
    b.link_follows = true
}

action unlink_clip(c: Clip) (did: "unlinked a clip") {
    c.link_follows = false
}

/// Moves a picture clip's own sound onto an audio clip of its own, linked to it.
action split_audio(p: Project, c: Clip) {
    if c.sound_split {
        return
    }
    let track = match p.tracks.find(t -> t.form == .audio) {
        .some(t) => t,
        .none => add_track(p, .audio),
    }
    let link = if c.link == "" { a_free_link(p) } else { c.link }
    p.clips.insert(
        Clip(
            name: "{c.name} (sound)",
            track: track,
            media: c.media,
            start: c.start,
            in_point: c.in_point,
            out_point: c.out_point,
            volume: c.volume,
            speed_rate: c.speed_rate,
            reverse: c.reverse,
            link: link,
            link_follows: true,
        ),
    )
    c.link = link
    c.link_follows = true
    c.sound_split = true
}

action add_effect(c: Clip, form: Text) (did: "added an effect to a clip") {
    c.effects.insert(Effect(form: form, amount: 1.0))
    redraw_clip(c)
}

action remove_effect(c: Clip, e: Effect) (did: "removed an effect from a clip") {
    c.effects.remove(e)
    redraw_clip(c)
}

/// How strongly one effect of the clip applies, applied to the picture at once.
action set_effect(c: Clip, e: Effect, amount: Float) (
    did: "changed the strength of a clip effect",
) {
    e.amount = amount.clamp(0.0, 1.0)
    redraw_clip(c)
}

/// Moves an effect up or down the clip's stack: the order decides what the picture goes through
/// first.
action move_effect(c: Clip, e: Effect, up: Bool) (did: "moved an effect") {
    let at = c.effects.index_of(e) ?? 0
    let to = if up { at - 1 } else { at + 1 }
    if to < 0 or to >= c.effects.len() {
        return
    }
    c.effects.move(e, to: to)
    redraw_clip(c)
}

/// Takes every effect off a clip.
action clear_effects(c: Clip) (
    icon: .x,
    label: "Remove every effect",
    did: "removed every effect from a clip",
) {
    for e in c.effects {
        c.effects.remove(e)
    }
    redraw_clip(c)
}

/// Takes a source out of the bin, and every clip that showed it with it.
destructive action delete_media(p: Project, m: Media) (
    icon: .trash_2,
    label: "Delete the source",
    did: "deleted a source",
) {
    for c in p.clips.filter(x -> x.media == m) {
        p.clips.remove(c)
    }
    p.media.remove(m)
    redraw(p)
}

/// Draws the frame the preview shows at `at`.
action preview(p: Project, at: Float) {
    draw_still(p, at)
}

/// The width a live frame is drawn at before the window shows it, and the height that gives the
/// cut's own shape.
fn live_width() -> Int {
    640
}

fn live_height(p: Project) -> Int {
    (640.0 * p.height.to_float() / p.width.to_float().max(1.0)).round().max(64)
}

/// Plays the cut from `at`: the device composites each frame as the playhead reaches it and
/// mixes the sound for the same moment, so the window shows the cut itself rather than a render
/// of it. A negative rate plays the footage and its sound backwards.
action play_cut(p: Project, at: Float, rate: Float) {
    stop_cut(p)
    // A play goes somewhere: a rate of nothing is normal speed.
    let rate = if rate.abs() < 0.01 { 1.0 } else { rate }
    let end = total(p)
    let from = if at >= end { 0.0 } else { at.max(0.0) }
    match engine.stream(
        "play",
        json.encode(
            LiveAsk(
                project: json.encode(shot(p)),
                from: from,
                rate: rate,
                width: live_width(),
                height: live_height(p),
                sound: true,
            ),
        ),
    ) {
        .ok(text) => match json.decode<JobAnswer>(text) {
            .ok(answer) => {
                p.live = answer.job
                p.live_rate = rate
                p.still_at = from
                p.trouble = ""
            }
            .err(why) => trouble(p, why),
        },
        .err(why) => {
            if not why.contains("is no op") { trouble(p, why) }
        }
    }
}

/// Stops the live play: the device stops compositing and the sound stops with the picture.
action stop_cut(p: Project) {
    if p.live != "" {
        engine.cancel(p.live)
        p.live = ""
        p.live_rate = 0.0
    }
}

/// Stops the live play where it stands, and draws that frame: what pause does.
action pause_cut(p: Project) {
    if p.live == "" {
        return
    }
    let at = live_at(p)
    stop_cut(p)
    draw_still(p, snap_time(p, if at >= 0.0 { at } else { p.still_at }))
}

/// One press of a shuttle control: the same way doubles the speed up to sixteen times, the
/// other way starts again at normal speed that way.
action shuttle(p: Project, at: Float, way: Float) {
    let faster = if p.live_rate * way > 0.0 { p.live_rate * 2.0 } else { way }
    play_cut(p, at, faster.clamp(-16.0, 16.0))
}

/// Stops the live play and draws the frame `at` in its place: what a jump or a frame step does.
action jump_to(p: Project, at: Float) {
    stop_cut(p)
    preview(p, at)
}

/// What the transport says the playhead is doing, which is nothing while it stands.
fn motion_words(p: Project) -> Text {
    if p.live == "" {
        ""
    } else if p.live_rate < 0.0 {
        std.say("Backwards {p.live_rate.abs().round()}×")
    } else if p.live_rate > 1.0 {
        std.say("Forwards {p.live_rate.round()}×")
    } else { std.say("Playing") }
}

/// Where the live play has the playhead now, or -1 when nothing plays.
action live_at(p: Project) -> Float {
    if p.live == "" {
        return -1.0
    }
    live_at_word(engine.state(p.live)) ?? -1.0
}

/// Where a live play's word says its playhead is, or nothing when it has not said yet.
fn live_at_word(word: Text) -> Option<Float> {
    match json.decode<LiveWord>(word) {
        .ok(said) => if said.at >= 0.0 { .some(said.at) } else { .none },
        .err(_) => .none,
    }
}

/// Scrubs to the second `at`: the live play stops, the frame under the playhead is drawn,
/// and a short piece of the sound there is played. A drag runs this at every move.
action scrub_to(p: Project, at: Float) {
    stop_cut(p)
    draw_still(p, snap_time(p, at))
    hear_scrub(p, snap_time(p, at))
}

/// Whether the live play is still running: a word of nowhere means it is just starting, and a
/// word at either end means it has stopped there.
action play_moving(p: Project) -> Bool {
    let at = live_at(p)
    if at < 0.0 {
        return true
    }
    at < total(p) and (p.live_rate >= 0.0 or at > 0.0)
}

/// Hands the device the cut as it now is: an edit made while the cut plays is seen as it is
/// made, rather than at the next play.
action refresh_live(p: Project) {
    if p.live == "" {
        return
    }
    match engine.call("cut", json.encode(CutAsk(job: p.live, project: json.encode(shot(p))))) {
        .ok(_) => {}
        .err(why) => trouble(p, why),
    }
}

/// The cut's sound where the playhead was dragged: a short snippet, not the timeline's running
/// sound.
action hear_scrub(p: Project, at: Float) {
    match engine.call(
        "scrub",
        json.encode(ScrubAsk(project: json.encode(shot(p)), at: at.max(0.0), seconds: 0.12)),
    ) {
        .ok(_) => {}
        .err(_) => {}
    }
}

/// Renders the cut to a file, refusing when the timeline has no clips or a source this device
/// cannot read would leave the film missing its footage.
action export_cut(p: Project, resolution: Text, container: Text, fps: Int) {
    if p.clips.is_empty() {
        trouble(p, std.say("Add at least one clip to the timeline before rendering."))
        return
    }
    let missing = missing_sources(p)
    if not missing.is_empty() {
        trouble(
            p,
            std.say(
                "Cannot export: {missing.join(", ")} is not on this device, so the film would miss that footage",
            ),
        )
        return
    }
    begin_render(p, resolution, container, fps)
}

/// The sources the render's range reaches for that this device does not have, by name.
fn missing_sources(p: Project) -> List<Text> {
    let from = render_from(p)
    let to = render_to(p)
    let reached = p.clips.filter(c -> c.start + shown(c) > from and c.start < to)
    p.media.filter(m -> m.missing and reached.any(c -> c.media == m)).map(m -> m.name)
}

/// The render moved on: how far it has got, as the window shows it.
action render_moved(p: Project, j: host.Job) {
    p.job_done = j.done
    p.job_total = j.total
}

/// The render ended: the file a person saves, or why it made none.
action render_done(p: Project, j: host.Job) {
    p.job = ""
    if j.state == .done {
        match json.decode<StillAnswer>(j.detail) {
            .ok(made) => {
                p.exported = made.url
                p.trouble = ""
                draw_still(p, render_from(p))
            }
            .err(why) => trouble(p, why),
        }
    } else if j.state == .failed { trouble(p, j.error) }
}

action cancel_render(p: Project) {
    if p.job != "" {
        engine.cancel(p.job)
        p.job = ""
    }
}

/// A clock a person reads: `1:04.5`.
// ---------------------------------------------------------------- the timeline's drawing
fn clock(seconds: Float) -> Text {
    let whole = seconds.max(0.0).floor()
    let minutes = whole / 60
    let rest = whole - minutes * 60
    let tenths = ((seconds.max(0.0) - whole.to_float()) * 10.0).floor().min(9)
    "{minutes}:{padded(rest)}.{tenths}"
}

fn padded(n: Int) -> Text {
    if n < 10 { "0{n}" } else { "{n}" }
}

/// One frame of the cut, in seconds: the grid a drag on the timeline lands on.
fn frame(p: Project) -> Float {
    if p.fps > 0.0 { 1.0 / p.fps } else { 0.0 }
}

/// How long a clip's incoming transition is drawn: its own length, a second by default.
fn lead_in(c: Clip) -> Float {
    if c.transition == "" {
        0.0
    } else if c.transition_duration > 0.0 { c.transition_duration } else { 1.0 }
}

/// One track as the timeline shows it: its name and toggles, and its clips with their frames,
/// their sound and their keyframes. A press chooses a clip, with Shift adds it and with the
/// command key toggles it; a drag of a chosen clip moves every chosen clip.
template view timeline_track(
    p: Project,
    t: Track,
    chosen: List<Clip>,
    selected: State<List<Text>>,
) {
    ui.TimelineTrack(item: t.id(), label: t.name, muted: t.muted, solo: t.solo, locked: t.locked) {
        on toggled_mute(m: Bool): set_track_muted(t, m)
        on toggled_solo(m: Bool): set_track_solo(t, m)
        on toggled_lock(m: Bool): set_track_locked(t, m)
        for c in p.clips.filter(x -> x.track == t) {
            ui.TimelineSpan(
                item: c.id(),
                label: c.name,
                start: c.start,
                length: shown(c),
                tone: if c.media.form == .audio {
                    .info
                } else if c.palette % 6 == 0 {
                    .accent
                } else if c.palette % 6 == 1 {
                    .info
                } else if c.palette % 6 == 2 {
                    .success
                } else if c.palette % 6 == 3 {
                    .warning
                } else if c.palette % 6 == 4 { .danger } else { .ink },
                selected: selected.contains(c.id()),
                frames: c.strips,
                peaks: if c.media.form == .audio { c.media.peaks } else { [] },
                keys: c.keys.map(k -> k.t),
                lead_in: lead_in(c),
            ) {
                on pressed(i): set(selected, picked(i, c.id(), selected))
                on moved(start: Float, track: Text): move_to(p, c, start, track, chosen)
                    .then(set(selected, after_drag(selected, c.id(), true)))
                on trimmed(start: Float, length: Float): trim_to(p, c, start, length)
                    .then(set(selected, after_drag(selected, c.id(), true)))
            }
        }
    }
}

/// What can be done to the clips chosen on the timeline, each with its key.
view edit_menu(
    p: Project,
    chosen: List<Clip>,
    playhead: State<Float>,
    selected: State<List<Text>>,
    scroll: State<Float>,
    span: Float,
) {
    let none = chosen.is_empty()
    ui.MenuButton(std.say("Edit"), icon: .pencil) {
        ui.MenuItem(std.say("Select all clips"), icon: .check, key: "Ctrl+A") {
            on choose: set(selected, p.clips.map(c -> c.id()))
        }
        ui.MenuItem(std.say("Blade at playhead"), icon: .scissors, key: "b") {
            on choose: cut_at(p, playhead).then(set(selected, []))
        }
        ui.MenuItem(std.say("Pause"), icon: .pause, key: "k") {
            on choose: pause_cut(p)
        }
        ui.MenuItem(std.say("Cut"), icon: .scissors, key: "Ctrl+X", disabled: none) {
            on choose: cut_clips(p, chosen).then(set(selected, []))
        }
        ui.MenuItem(std.say("Copy"), icon: .copy, key: "Ctrl+C", disabled: none) {
            on choose: copy_clips(p, chosen)
        }
        ui.MenuItem(std.say("Paste at the playhead"), icon: .clipboard_paste, key: "Ctrl+V") {
            on choose: {
                let made = paste_clips(p, playhead)
                set(selected, made)
            }
        }
        ui.MenuItem(std.say("Duplicate"), icon: .copy, key: "Ctrl+D", disabled: none) {
            on choose: {
                let copies = duplicate_clips(p, chosen)
                set(selected, copies)
            }
        }
        ui.MenuItem(
            std.say("Delete"),
            icon: .trash_2,
            key: "Delete",
            destructive: true,
            disabled: none,
        ) {
            on choose: remove_clips(p, chosen).then(set(selected, []))
        }
        ui.MenuItem(
            std.say("Delete and close the gap"),
            icon: .scissors,
            key: "Shift+Delete",
            destructive: true,
            disabled: none,
        ) {
            on choose: ripple_delete(p, chosen).then(set(selected, []))
        }
        ui.MenuItem(std.say("Trim the start to the playhead"), key: "i", disabled: none) {
            on choose: trim_start(p, chosen, playhead)
        }
        ui.MenuItem(std.say("Trim the end to the playhead"), key: "o", disabled: none) {
            on choose: trim_end(p, chosen, playhead)
        }
        ui.MenuItem(
            std.say("Nudge a frame earlier"),
            key: if none { .none } else { .some("Left") },
            disabled: none,
        ) {
            on choose: nudge(p, chosen, -1)
        }
        ui.MenuItem(
            std.say("Nudge a frame later"),
            key: if none { .none } else { .some("Right") },
            disabled: none,
        ) {
            on choose: nudge(p, chosen, 1)
        }
        ui.MenuItem(
            std.say("Nudge a second earlier"),
            key: if none { .none } else { .some("Shift+Left") },
            disabled: none,
        ) {
            on choose: nudge(p, chosen, 0 - p.fps.round())
        }
        ui.MenuItem(
            std.say("Nudge a second later"),
            key: if none { .none } else { .some("Shift+Right") },
            disabled: none,
        ) {
            on choose: nudge(p, chosen, p.fps.round())
        }
        ui.MenuItem(std.say("Previous marker"), icon: .chevron_left, key: ",") {
            on choose: set(playhead, previous_mark(p, playhead))
        }
        ui.MenuItem(std.say("Next marker"), icon: .chevron_right, key: ".") {
            on choose: set(playhead, next_mark(p, playhead))
        }
        ui.MenuItem(
            std.say("Go to where the mix clipped"),
            icon: .locate_fixed,
            key: if p.clips_at.is_empty() { .none } else { .some("c") },
            disabled: p.clips_at.is_empty(),
        ) {
            on choose: set(playhead, next_clip_point(p, playhead))
                .then(jump_to(p, next_clip_point(p, playhead)))
        }
        if let c = chosen.last() {
            ui.MenuItem(std.say("Go to the clip"), icon: .locate_fixed, key: "g") {
                on choose: set(playhead, c.start).then(set(scroll, (c.start - span / 4.0).max(0.0)))
            }
        }
    }
}

/// The editor: the bin on the left, the preview over the timeline in the middle, and the
/// inspector on the right.
// ---------------------------------------------------------------- the window
view window(e: Editor) {
    let p = shown_project(e)
    if let p = p {
        editor_workspace(e, p)
    } else {
        ui.EmptyState(
            std.say("No cut yet"),
            message: std.say("Start one, or open a video in the editor"),
            icon: .film,
            action: std.say("New project"),
        ) {
            on act: new_project(e)
        }
    }
}

/// The full NLE workspace for a project: collapsible Media Bin & Projects sidebar, preview
/// monitor + transport + full-width timeline in the centre, and a scrollable docked inspector on
/// the right (Inspect, Mix, Project, Export).
template view editor_workspace(e: Editor, p: Project) {
    state playhead: Float = 0.0
    state span: Float = 20.0
    state timeline_scroll: Float = 0.0
    state selected: List<Text> = []
    state picked_media: Text = ""
    state tab: Text = "clip"
    state inspector_pane: Text = "inspect"
    state inspector_open: Bool = true
    state help_open: Bool = false
    state curve_channel: Text = "master"
    state resolution: Text = "1080"
    state container: Text = "mp4"
    state rate: Text = "30"
    state snap: Bool = true
    state trim_mode: Text = "standard"
    // What the live play says of itself: the timeline second it has reached, in the word
    // the device pushes with every few frames it draws.
    let live_word = if p.live != "" { live_at_word(engine.state(p.live)) } else { .none }
    // The playhead as the toolbar, the ruler and the clock draw it: the live play's own
    // word while the cut plays, so the head moves with the picture rather than once a second,
    // and the frame that stands otherwise.
    let head = live_word ?? if p.still_at >= 0.0 { p.still_at } else { playhead }
    // A play that reached the cut's end has stopped: the picture stands where it stopped,
    // and the transport offers the play again.
    let ended = match live_word {
        .some(at) => at >= total(p) or p.live_rate < 0.0 and at <= 0.0,
        .none => false,
    }
    let live = p.live != "" and not ended
    if live {
        every 1s: set(playhead, live_at_word(engine.state(p.live)) ?? playhead).then(hear_mix(p))
    }
    let chosen = p.clips.filter(c -> selected.contains(c.id()))
    // Where the person works in the cut, as presence: the playhead's second, and the clip
    // they chose — its start, its track and its length — in the timeline's own units. The
    // platform says it to the workspace, and the timeline draws everyone else's from it.
    let at_clip = chosen.first()
    let clip_start = if let c = at_clip { c.start } else { head }
    let clip_row = if let c = at_clip {
        ordered_tracks(p).map(t -> t.id()).index_of(c.track.id()) ?? 0
    } else { 0 }
    let clip_length = if let c = at_clip { shown(c) } else { 0.0 }
    let clip_rows = if at_clip == .none { 0.0 } else { 1.0 }
    presence(p, head, 0.0, clip_start, clip_row.to_float(), clip_length, clip_rows)
    let clip = clip_named(p, selected.last() ?? "")
    let media = p.media.find(m -> m.id() == picked_media)
    let pct = percent(p)
    let title = if p.job != "" {
        std.say("Rendering the cut… {pct}%")
    } else if p.exported != "" {
        std.say("The film “{p.name}” is ready")
    } else { p.name }
    ui.NavShell(content_kind: .canvas, title: title, sidebar_title: std.say("Media")) {
        on drop(files: List<File>): import_files(p, files)
        actions: {
            ui.SearchButton()
            ui.Button(std.say("Import"), icon: .file_plus, key: "Ctrl+O") {
                on press: file.choose(
                    import_one(p),
                    accept: [
                        ".mp4",
                        ".mov",
                        ".mkv",
                        ".webm",
                        ".mp3",
                        ".wav",
                        ".png",
                        ".jpg",
                        ".jpeg",
                    ],
                )
            }
            ui.Button(
                if p.job != "" { std.say("Export {pct}%") } else { std.say("Export") },
                icon: .upload,
                role: .primary,
                key: "Ctrl+E",
            ) {
                on press: set(inspector_pane, "export")
            }
            ui.MenuButton(std.say("Project"), icon: .folder_open) {
                ui.MenuItem(std.say("New project"), icon: .plus) {
                    on choose: new_project(e).then(set(playhead, 0.0)).then(set(selected, []))
                }
                ui.MenuItem(std.say("Open a project"), icon: .folder_open, key: "Ctrl+Shift+O") {
                    on choose: file.choose(open_project_file(e), accept: [".tlvp"])
                }
                ui.MenuItem(std.say("Save the project"), icon: .save, key: "Ctrl+Shift+S") {
                    on choose: file.save(save_project(p), name: "{p.name}.tlvp")
                }
            }
            ui.Button(
                "",
                icon: .circle_help,
                icon_only: true,
                accessible_name: std.say("Keyboard shortcuts"),
                key: "Shift+?",
            ) {
                on press: set(help_open, not help_open)
            }
        }
        sidebar: {
            scroll(fill) {
                stack(gap: .related, padding: .section) {
                    ui.Button(std.say("Import media"), icon: .folder_open) {
                        on press: file.choose(
                            import_one(p),
                            accept: [
                                ".mp4",
                                ".mov",
                                ".mkv",
                                ".webm",
                                ".mp3",
                                ".wav",
                                ".png",
                                ".jpg",
                                ".jpeg",
                            ],
                        )
                    }
                    row(gap: .tight, wrap: true) {
                        ui.Button(std.say("Add title"), icon: .type, key: "t") {
                            on press: {
                                let added = add_title(p, std.say("Title"), playhead)
                                set(picked_media, added.id())
                                    .then(set(selected, []))
                                    .then(
                                        set(inspector_pane, "inspect"),
                                    )
                                    .then(
                                        set(inspector_open, true),
                                    )
                            }
                        }
                        ui.MenuButton(std.say("Add shape"), icon: .layers) {
                            ui.MenuItem(std.say("Rectangle")) {
                                on choose: {
                                    let added = add_shape(p, "rect", playhead)
                                    set(picked_media, added.id())
                                        .then(
                                            set(selected, []),
                                        )
                                        .then(
                                            set(inspector_pane, "inspect"),
                                        )
                                        .then(
                                            set(inspector_open, true),
                                        )
                                }
                            }
                            ui.MenuItem(std.say("Circle")) {
                                on choose: {
                                    let added = add_shape(p, "circle", playhead)
                                    set(picked_media, added.id())
                                        .then(
                                            set(selected, []),
                                        )
                                        .then(
                                            set(inspector_pane, "inspect"),
                                        )
                                        .then(
                                            set(inspector_open, true),
                                        )
                                }
                            }
                            ui.MenuItem(std.say("Triangle")) {
                                on choose: {
                                    let added = add_shape(p, "triangle", playhead)
                                    set(picked_media, added.id())
                                        .then(
                                            set(selected, []),
                                        )
                                        .then(
                                            set(inspector_pane, "inspect"),
                                        )
                                        .then(
                                            set(inspector_open, true),
                                        )
                                }
                            }
                            ui.MenuItem(std.say("Pill")) {
                                on choose: {
                                    let added = add_shape(p, "pill", playhead)
                                    set(picked_media, added.id())
                                        .then(
                                            set(selected, []),
                                        )
                                        .then(
                                            set(inspector_pane, "inspect"),
                                        )
                                        .then(
                                            set(inspector_open, true),
                                        )
                                }
                            }
                            ui.MenuItem(std.say("Bar")) {
                                on choose: {
                                    let added = add_shape(p, "bar", playhead)
                                    set(picked_media, added.id())
                                        .then(
                                            set(selected, []),
                                        )
                                        .then(
                                            set(inspector_pane, "inspect"),
                                        )
                                        .then(
                                            set(inspector_open, true),
                                        )
                                }
                            }
                            ui.MenuItem(std.say("Ring")) {
                                on choose: {
                                    let added = add_shape(p, "ring", playhead)
                                    set(picked_media, added.id())
                                        .then(
                                            set(selected, []),
                                        )
                                        .then(
                                            set(inspector_pane, "inspect"),
                                        )
                                        .then(
                                            set(inspector_open, true),
                                        )
                                }
                            }
                            ui.MenuItem(std.say("Studio backdrop")) {
                                on choose: {
                                    let added = add_shape(p, "backdrop_gradient", playhead)
                                    set(picked_media, added.id())
                                        .then(
                                            set(selected, []),
                                        )
                                        .then(
                                            set(inspector_pane, "inspect"),
                                        )
                                        .then(
                                            set(inspector_open, true),
                                        )
                                }
                            }
                            ui.MenuItem(std.say("Poster grid")) {
                                on choose: {
                                    let added = add_shape(p, "backdrop_grid", playhead)
                                    set(picked_media, added.id())
                                        .then(
                                            set(selected, []),
                                        )
                                        .then(
                                            set(inspector_pane, "inspect"),
                                        )
                                        .then(
                                            set(inspector_open, true),
                                        )
                                }
                            }
                            ui.MenuItem(std.say("Bauhaus dither")) {
                                on choose: {
                                    let added = add_shape(p, "dither_bauhaus", playhead)
                                    set(picked_media, added.id())
                                        .then(
                                            set(selected, []),
                                        )
                                        .then(
                                            set(inspector_pane, "inspect"),
                                        )
                                        .then(
                                            set(inspector_open, true),
                                        )
                                }
                            }
                            ui.MenuItem(std.say("Accent glow")) {
                                on choose: {
                                    let added = add_shape(p, "glow", playhead)
                                    set(picked_media, added.id())
                                        .then(
                                            set(selected, []),
                                        )
                                        .then(
                                            set(inspector_pane, "inspect"),
                                        )
                                        .then(
                                            set(inspector_open, true),
                                        )
                                }
                            }
                            ui.MenuItem(std.say("Border frame")) {
                                on choose: {
                                    let added = add_shape(p, "frame", playhead)
                                    set(picked_media, added.id())
                                        .then(
                                            set(selected, []),
                                        )
                                        .then(
                                            set(inspector_pane, "inspect"),
                                        )
                                        .then(
                                            set(inspector_open, true),
                                        )
                                }
                            }
                            ui.MenuItem(std.say("Animated mesh")) {
                                on choose: {
                                    let added = add_shape(p, "shader_mesh", playhead)
                                    set(picked_media, added.id())
                                        .then(
                                            set(selected, []),
                                        )
                                        .then(
                                            set(inspector_pane, "inspect"),
                                        )
                                        .then(
                                            set(inspector_open, true),
                                        )
                                }
                            }
                            ui.MenuItem(std.say("3D perspective grid")) {
                                on choose: {
                                    let added = add_shape(p, "shader_grid_3d", playhead)
                                    set(picked_media, added.id())
                                        .then(
                                            set(selected, []),
                                        )
                                        .then(
                                            set(inspector_pane, "inspect"),
                                        )
                                        .then(
                                            set(inspector_open, true),
                                        )
                                }
                            }
                            ui.MenuItem(std.say("Kinetic Bauhaus")) {
                                on choose: {
                                    let added = add_shape(p, "shader_bauhaus_kinetic", playhead)
                                    set(picked_media, added.id())
                                        .then(
                                            set(selected, []),
                                        )
                                        .then(
                                            set(inspector_pane, "inspect"),
                                        )
                                        .then(
                                            set(inspector_open, true),
                                        )
                                }
                            }
                            ui.MenuItem(std.say("Pointer cursor")) {
                                on choose: {
                                    let added = add_shape(p, "cursor", playhead)
                                    set(picked_media, added.id())
                                        .then(
                                            set(selected, []),
                                        )
                                        .then(
                                            set(inspector_pane, "inspect"),
                                        )
                                        .then(
                                            set(inspector_open, true),
                                        )
                                }
                            }
                        }
                    }
                    if not p.media.is_empty() {
                        ui.Section(std.say("Sources")) {
                            for m in p.media.sort_by(x -> x.name) {
                                stack(gap: .tight) {
                                    if m.still != "" {
                                        ui.Image(
                                            m.still,
                                            alt: m.name,
                                            fit: .cover,
                                            aspect: 16.0 / 9.0,
                                            min: 4rem,
                                            max: 7rem,
                                        )
                                    }
                                    row(gap: .tight, align: .center) {
                                        stack(fill) {
                                            ui.ListRow(
                                                m.name,
                                                item: m,
                                                icon: if m.missing {
                                                    .triangle_alert
                                                } else if m.form == .audio {
                                                    .music
                                                } else if m.form == .image {
                                                    .image
                                                } else if m.form == .title {
                                                    .type
                                                } else if m.form == .shape {
                                                    .layers
                                                } else { .film },
                                                meta: if m.missing {
                                                    std.say("Not on this device")
                                                } else if m.form == .title {
                                                    std.say("Title")
                                                } else if m.form == .shape {
                                                    std.say("Shape")
                                                } else { clock(m.duration) },
                                                selected: m.id() == picked_media,
                                            ) {
                                                on activate: set(picked_media, m.id())
                                                    .then(
                                                        set(selected, []),
                                                    )
                                                    .then(
                                                        set(inspector_pane, "inspect"),
                                                    )
                                                    .then(
                                                        set(inspector_open, true),
                                                    )
                                            }
                                        }
                                        ui.Button(
                                            "",
                                            icon: .plus,
                                            icon_only: true,
                                            accessible_name: std.say(
                                                "Place {m.name} at the playhead",
                                            ),
                                        ) {
                                            on press: place_media(p, m, playhead)
                                        }
                                    }
                                }
                            }
                        }
                    }
                    ui.NavList(selected: p.id()) {
                        ui.NavSection(std.say("Projects")) {
                            for project in e.projects.sort_by(x -> x.name) {
                                ui.NavItem(project.id(), project.name, icon: .film, item: project) {
                                    on select: open_project(e, project)
                                        .then(
                                            set(selected, []),
                                        )
                                        .then(
                                            set(picked_media, ""),
                                        )
                                        .then(
                                            set(playhead, 0.0),
                                        )
                                }
                            }
                        }
                    }
                }
            }
        }
        content: {
            stack(gap: .related, padding: .related, fill) {
                // The preview monitor: live composited stream while playing, still frame when
                // paused, a clean stage summary when clips are on the timeline, or an empty
                // prompt when empty.
                stack(gap: .tight, fill) {
                    if p.live != "" {
                        ui.Image("tilo-live://{p.live}", alt: p.name, fit: .contain, fill)
                    } else if p.still != "" {
                        ui.Image(p.still, alt: p.name, fit: .contain, fill)
                    } else if not p.clips.is_empty() {
                        ui.Card(fill) {
                            stack(gap: .tight, padding: .section, align: .center, fill) {
                                spacer()
                                ui.Text(p.name, role: .title)
                                ui.Facts {
                                    ui.Fact("{p.width}×{p.height}")
                                    ui.Fact("{p.fps} fps")
                                    ui.Fact("{clock(head)} of {clock(total(p))}")
                                }
                                spacer()
                            }
                        }
                    } else {
                        ui.EmptyState(
                            std.say("Nothing to show yet"),
                            message: std.say("Import a clip or add a title to start cutting"),
                            icon: .film,
                            inline: true,
                        )
                    }
                }
                scroll(fill) {
                    stack(gap: .related) {
                        if p.job != "" {
                            row(gap: .tight, align: .center) {
                                ui.ProgressBar(
                                    value: .some(
                                        if p.job_total > 0 {
                                            p.job_done.to_float() / p.job_total.to_float()
                                        } else { 0.0 },
                                    ),
                                    label: std.say("Rendering the film"),
                                )
                                ui.Button(std.say("Stop the render"), icon: .x) {
                                    on press: cancel_render(p)
                                }
                            }
                        }
                        if p.trouble != "" {
                            ui.Banner(
                                std.say("The engine could not do that"),
                                message: p.trouble,
                                kind: .error,
                                action: std.say("Dismiss"),
                            ) {
                                on act: clear_trouble(p)
                            }
                        }
                        // The transport bar: frame stepping, J/K/L shuttle, timecode, render range.
                        row(gap: .tight, align: .center, wrap: true) {
                            ui.Button(
                                "",
                                icon: .chevrons_left,
                                icon_only: true,
                                accessible_name: std.say("Jump to the start"),
                                key: "Home",
                            ) {
                                on press: jump_to(p, 0.0).then(set(playhead, 0.0))
                            }
                            ui.Button(
                                "",
                                icon: .skip_back,
                                icon_only: true,
                                accessible_name: std.say("Back a second"),
                                key: if selected.is_empty() {
                                    .some("Shift+Left")
                                } else { .none },
                            ) {
                                on press: jump_to(p, (playhead - 1.0).max(0.0))
                                    .then(
                                        set(playhead, (playhead - 1.0).max(0.0)),
                                    )
                            }
                            ui.Button(
                                "",
                                icon: .chevron_left,
                                icon_only: true,
                                accessible_name: std.say("Back a frame"),
                                key: if selected.is_empty() { .some("Left") } else { .none },
                            ) {
                                on press: jump_to(p, stepped(p, playhead, -1))
                                    .then(
                                        set(playhead, stepped(p, playhead, -1)),
                                    )
                            }
                            // Shuttle: each press the same way doubles the speed, and the
                            // other way starts again at normal speed that way.
                            ui.Button(
                                "",
                                icon: .rewind,
                                icon_only: true,
                                accessible_name: std.say(
                                    "Play backwards, faster with each press",
                                ),
                                key: "j",
                            ) {
                                on press: session(e).then(shuttle(p, playhead, -1.0))
                            }
                            if live {
                                ui.Button(
                                    "",
                                    icon: .pause,
                                    icon_only: true,
                                    role: .primary,
                                    accessible_name: std.say("Pause"),
                                    key: "Space",
                                ) {
                                    on press: pause_cut(p)
                                }
                            } else {
                                ui.Button(
                                    "",
                                    icon: .play,
                                    icon_only: true,
                                    role: .primary,
                                    accessible_name: std.say("Play the cut"),
                                    key: "Space",
                                ) {
                                    on press: session(e).then(play_cut(p, playhead, 1.0))
                                }
                            }
                            ui.Button(
                                "",
                                icon: .fast_forward,
                                icon_only: true,
                                accessible_name: std.say("Play faster with each press"),
                                key: "l",
                            ) {
                                on press: session(e).then(shuttle(p, playhead, 1.0))
                            }
                            ui.Button(
                                "",
                                icon: .chevron_right,
                                icon_only: true,
                                accessible_name: std.say("Forward a frame"),
                                key: if selected.is_empty() { .some("Right") } else { .none },
                            ) {
                                on press: jump_to(p, stepped(p, playhead, 1))
                                    .then(
                                        set(playhead, stepped(p, playhead, 1)),
                                    )
                            }
                            ui.Button(
                                "",
                                icon: .skip_forward,
                                icon_only: true,
                                accessible_name: std.say("Forward a second"),
                                key: if selected.is_empty() {
                                    .some("Shift+Right")
                                } else { .none },
                            ) {
                                on press: jump_to(p, playhead + 1.0)
                                    .then(
                                        set(playhead, playhead + 1.0),
                                    )
                            }
                            ui.Button(
                                "",
                                icon: .chevrons_right,
                                icon_only: true,
                                accessible_name: std.say("Jump to the end"),
                                key: "End",
                            ) {
                                on press: jump_to(p, total(p)).then(set(playhead, total(p)))
                            }
                            if live {
                                ui.Text(motion_words(p), role: .caption, secondary: true)
                            }
                            ui.Text(clock(head), role: .label, numeric: true)
                            ui.Text(
                                "/ {clock(total(p))}",
                                role: .caption,
                                secondary: true,
                                numeric: true,
                            )
                            ui.Button(
                                "",
                                icon: .arrow_right,
                                icon_only: true,
                                accessible_name: std.say("Mark in"),
                                key: "Shift+I",
                            ) {
                                on press: mark_in(p, playhead)
                            }
                            ui.Button(
                                "",
                                icon: .arrow_left,
                                icon_only: true,
                                accessible_name: std.say("Mark out"),
                                key: "Shift+O",
                            ) {
                                on press: mark_out(p, playhead)
                            }
                            if p.mark_in >= 0.0 or p.mark_out >= 0.0 {
                                ui.Button(std.say("Clear"), icon: .x, key: "Shift+X") {
                                    on press: clear_marks(p)
                                }
                            }
                            ui.Button(
                                "",
                                icon: .image,
                                icon_only: true,
                                accessible_name: std.say("Frame"),
                            ) {
                                on press: preview(p, playhead)
                            }
                            if let s = e.playing {
                                if let out = s.outputs.find(x -> x.device != "") {
                                    ui.LevelMeter(
                                        source: out.device,
                                        output: true,
                                        running: live,
                                        label: std.say("What the cut plays through"),
                                    )
                                }
                            }
                        }
                        // The timeline: toolbar over the multi-track editor.
                        stack(gap: .tight) {
                            row(gap: .tight, align: .center, wrap: true) {
                                ui.Button(
                                    "",
                                    icon: .minus,
                                    icon_only: true,
                                    accessible_name: std.say("Zoom out"),
                                    key: "-",
                                ) {
                                    on press: set(span, (span * 2.0).clamp(1.0, 3600.0))
                                }
                                ui.Button(
                                    "",
                                    icon: .plus,
                                    icon_only: true,
                                    accessible_name: std.say("Zoom in"),
                                    key: "=",
                                ) {
                                    on press: set(span, (span / 2.0).clamp(1.0, 3600.0))
                                }
                                ui.Button(std.say("Fit"), icon: .maximize, key: "z") {
                                    on press: set(span, total(p).max(2.0))
                                        .then(
                                            set(timeline_scroll, 0.0),
                                        )
                                }
                                ui.Button(
                                    if snap { std.say("Snap on") } else { std.say("Snap off") },
                                    icon: .locate_fixed,
                                    key: "n",
                                ) {
                                    on press: set(snap, not snap)
                                }
                                ui.MenuButton(
                                    if trim_mode == "ripple" {
                                        std.say("Ripple")
                                    } else if trim_mode == "roll" {
                                        std.say("Roll")
                                    } else if trim_mode == "slip" {
                                        std.say("Slip")
                                    } else { std.say("Select") },
                                    icon: .scissors,
                                ) {
                                    ui.MenuItem(
                                        std.say("Select"),
                                        checked: trim_mode == "standard",
                                    ) {
                                        on choose: set(trim_mode, "standard")
                                    }
                                    ui.MenuItem(
                                        std.say("Ripple trim"),
                                        checked: trim_mode == "ripple",
                                    ) {
                                        on choose: set(trim_mode, "ripple")
                                    }
                                    ui.MenuItem(
                                        std.say("Roll trim"),
                                        checked: trim_mode == "roll",
                                    ) {
                                        on choose: set(trim_mode, "roll")
                                    }
                                    ui.MenuItem(
                                        std.say("Slip edit"),
                                        checked: trim_mode == "slip",
                                    ) {
                                        on choose: set(trim_mode, "slip")
                                    }
                                }
                                ui.Button(
                                    "",
                                    icon: .chevron_left,
                                    icon_only: true,
                                    accessible_name: std.say("Earlier"),
                                ) {
                                    on press: set(
                                        timeline_scroll,
                                        (timeline_scroll - span / 2.0).max(0.0),
                                    )
                                }
                                ui.Button(
                                    "",
                                    icon: .chevron_right,
                                    icon_only: true,
                                    accessible_name: std.say("Later"),
                                ) {
                                    on press: set(timeline_scroll, timeline_scroll + span / 2.0)
                                }
                                ui.Button(std.say("Split"), icon: .scissors, key: "s") {
                                    on press: cut_at(p, playhead).then(set(selected, []))
                                }
                                if side_by_side_available(p, playhead) {
                                    ui.Button(std.say("Place side by side"), icon: .columns_2) {
                                        on press: place_two_angles(p, playhead)
                                    }
                                }
                                if cut_sides(p, playhead).any(c -> on_side(c)) {
                                    ui.Button(std.say("Unplace the angles"), icon: .undo_2) {
                                        on press: unplace_two_angles(p, playhead)
                                    }
                                }
                                if not chosen.is_empty() {
                                    if let active_c = clip {
                                        ui.Button(std.say("Freeze"), icon: .pause) {
                                            on press: freeze_frame(p, active_c, playhead)
                                        }
                                    }
                                    ui.Button(std.say("Delete"), icon: .trash_2) {
                                        on press: remove_clips(p, chosen).then(set(selected, []))
                                    }
                                }
                                ui.Button(std.say("Marker"), icon: .flag, key: "m") {
                                    on press: add_marker(p, playhead)
                                }
                                edit_menu(p, chosen, playhead, selected, timeline_scroll, span)
                                ui.TextInput(placeholder: std.say("Go to 1:02.5"), key: "Ctrl+G") {
                                    on submit(typed): set(playhead, timecode(p, typed, playhead))
                                }
                                spacer()
                                ui.MenuButton(std.say("Track"), icon: .plus) {
                                    ui.MenuItem(std.say("Add a video track"), icon: .film) {
                                        on choose: add_track(p, .video)
                                    }
                                    ui.MenuItem(std.say("Add a sound track"), icon: .music) {
                                        on choose: add_track(p, .audio)
                                    }
                                }
                            }
                            ui.TrackTimeline(
                                label: std.say("The timeline"),
                                span: span,
                                scroll: timeline_scroll,
                                playhead: head,
                                length: total(p),
                                clips: p.clips_at,
                                step: frame(p),
                                peers: timeline_peers(p),
                            ) {
                                on scrub(t: Float): set(playhead, t).then(scrub_to(p, t))
                                on seek(t: Float): set(playhead, t).then(jump_to(p, t))
                                on zoomed(s: Float): set(span, s)
                                on scrolled(s: Float): set(timeline_scroll, s)
                                on press(t: Float): set(selected, []).then(set(playhead, t))
                                for t in ordered_tracks(p) {
                                    timeline_track(p, t, chosen, selected)
                                }
                                markers: {
                                    for k in p.markers {
                                        ui.TimelineMarker(
                                            label: k.name,
                                            at: k.t,
                                            tone: if k.palette % 6 == 0 {
                                                .accent
                                            } else if k.palette % 6 == 1 {
                                                .info
                                            } else if k.palette % 6 == 2 {
                                                .success
                                            } else if k.palette % 6 == 3 {
                                                .warning
                                            } else if k.palette % 6 == 4 {
                                                .danger
                                            } else { .ink },
                                        ) {
                                            on moved(at: Float): move_marker(p, k, at)
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        inspector: {
            if inspector_open {
                scroll(fill) {
                    stack(gap: .related, padding: .related) {
                        ui.ToggleGroup(
                            selected: if inspector_pane == "mix" {
                                1
                            } else if inspector_pane == "project" {
                                2
                            } else if inspector_pane == "export" { 3 } else { 0 },
                        ) {
                            ui.Segment(std.say("Inspect")) {
                                on press: set(inspector_pane, "inspect")
                            }
                            ui.Segment(std.say("Mix")) {
                                on press: set(inspector_pane, "mix")
                            }
                            ui.Segment(std.say("Project")) {
                                on press: set(inspector_pane, "project")
                            }
                            ui.Segment(std.say("Export")) {
                                on press: set(inspector_pane, "export")
                            }
                        }
                        if p.over_db > 0.0 {
                            ui.Banner(
                                std.say("The mix is {over_words(p)} over full scale"),
                                message: if p.clips_at.is_empty() {
                                    std.say(
                                        "The mix is the sum of every track, so bringing them all down keeps the balance",
                                    )
                                } else {
                                    std.say(
                                        "In {p.clips_at.len()} places; the mix is the sum of every track, so bringing them all down keeps the balance",
                                    )
                                },
                                kind: .warning,
                            )
                            row(gap: .tight, align: .center, wrap: true) {
                                if not p.clips_at.is_empty() {
                                    ui.Button(
                                        std.say("Go to where it clipped"),
                                        icon: .locate_fixed,
                                    ) {
                                        on press: set(playhead, next_clip_point(p, playhead))
                                            .then(
                                                jump_to(p, next_clip_point(p, playhead)),
                                            )
                                    }
                                }
                                ui.Button(std.say("Bring the mix down"), icon: .volume_2) {
                                    on press: trim_tracks(p, p.over_db)
                                }
                            }
                        }
                        if inspector_pane == "export" {
                            ui.Section(std.say("Export")) {
                                export_controls(p, resolution, container, rate)
                            }
                        } else if inspector_pane == "project" {
                            project_inspector(p)
                        } else if inspector_pane == "mix" {
                            mix_inspector(p, playhead)
                        } else if clip == .none and media == .none {
                            project_inspector(p)
                            ui.Section(std.say("Export")) {
                                export_controls(p, resolution, container, rate)
                            }
                        } else {
                            inspector(
                                p,
                                clip,
                                media,
                                tab,
                                resolution,
                                container,
                                rate,
                                playhead,
                                live,
                                curve_channel,
                            )
                        }
                    }
                }
            }
        }
    }
    if help_open {
        shortcuts_help(help_open)
    }
}

/// Project settings, delivery format presets, render range and markers.
template view project_inspector(p: Project) {
    ui.Section(std.say("The cut")) {
        ui.TextInput(bind: p.name, placeholder: std.say("Project name"))
        row(gap: .tight, wrap: true) {
            ui.Chip(
                "1080p 16:9",
                selected: p.width == 1920 and p.height == 1080 and p.fps == 30.0,
            ) {
                on press: apply_preset(p, 1920, 1080, 30.0)
            }
            ui.Chip("1080p 60", selected: p.width == 1920 and p.height == 1080 and p.fps == 60.0) {
                on press: apply_preset(p, 1920, 1080, 60.0)
            }
            ui.Chip("4K 16:9", selected: p.width == 3840 and p.height == 2160) {
                on press: apply_preset(p, 3840, 2160, 30.0)
            }
            ui.Chip("Vertical 9:16", selected: p.width == 1080 and p.height == 1920) {
                on press: apply_preset(p, 1080, 1920, 30.0)
            }
            ui.Chip("Square 1:1", selected: p.width == 1080 and p.height == 1080) {
                on press: apply_preset(p, 1080, 1080, 30.0)
            }
        }
        ui.NumberInput(
            bind: p.fps,
            label: std.say("Frames a second"),
            min: 1.0,
            max: 240.0,
            step: 1.0,
        )
        ui.NumberInput(bind: p.width, label: std.say("Width"), min: 16.0, max: 8192.0, step: 2.0)
        ui.NumberInput(bind: p.height, label: std.say("Height"), min: 16.0, max: 8192.0, step: 2.0)
        if p.mark_in >= 0.0 or p.mark_out >= 0.0 {
            ui.Facts {
                ui.Fact(clock(render_from(p)), label: std.say("Renders from"), icon: .arrow_right)
                ui.Fact(clock(render_to(p)), label: std.say("to"), icon: .arrow_left)
            }
        }
    }
    if not p.markers.is_empty() {
        ui.Section(std.say("Markers")) {
            for k in p.markers.sort_by(x -> x.t) {
                row(gap: .tight, align: .center) {
                    ui.EditableLabel(bind: k.name, label: std.say("Rename the mark"))
                    ui.Text(clock(k.t), role: .caption, numeric: true)
                    ui.Button(
                        "",
                        icon: .trash_2,
                        icon_only: true,
                        accessible_name: std.say("Remove the mark"),
                    ) {
                        on press: remove_marker(p, k)
                    }
                }
                ui.TextInput(bind: k.note, placeholder: std.say("What it marks"))
            }
        }
    }
}

/// The track mixer, 3-band EQ presets, auto-ducking, master bus limiter and clipping detector.
template view mix_inspector(p: Project, playhead: State<Float>) {
    ui.Section(std.say("Master bus")) {
        ui.Slider(
            bind: p.master_gain_db,
            label: std.say("Master level, dB"),
            min: -60.0,
            max: 12.0,
            step: 0.5,
            shows_value: true,
        ) {
            on change(v): set_master_gain(p, v)
        }
        ui.Toggle(shown: p.master_limiter, label: std.say("Soft-knee limiter")) {
            on check(on): set_master_limiter(p, on)
        }
        ui.Button(std.say("Check the mix"), icon: .activity) {
            on press: check_mix(p)
        }
    }
    ui.Section(std.say("Tracks")) {
        for t in ordered_tracks(p) {
            stack(gap: .tight) {
                row(gap: .tight, align: .center) {
                    ui.TextInput(bind: t.name, placeholder: std.say("Track name"), fill)
                    ui.Button(
                        "",
                        icon: .trash_2,
                        icon_only: true,
                        accessible_name: std.say("Delete the track {t.name}"),
                    ) {
                        on press: delete_track(p, t)
                    }
                }
                ui.Toggle(
                    shown: t.muted,
                    label: if t.form == .video { std.say("Hide") } else { std.say("Mute") },
                ) {
                    on check(on): set_track_muted(t, on)
                }
                ui.Toggle(shown: t.solo, label: std.say("Solo")) {
                    on check(on): set_track_solo(t, on)
                }
                ui.Toggle(shown: t.locked, label: std.say("Lock")) {
                    on check(on): set_track_locked(t, on)
                }
                ui.Slider(
                    bind: t.gain_db,
                    label: std.say("Level, dB"),
                    min: -60.0,
                    max: 12.0,
                    step: 0.5,
                    shows_value: true,
                ) {
                    on change(v): set_track_gain(t, v)
                }
                ui.Slider(
                    bind: t.pan,
                    label: std.say("Pan"),
                    min: -1.0,
                    max: 1.0,
                    step: 0.05,
                    shows_value: true,
                ) {
                    on change(v): set_track_pan(t, v)
                }
                row(gap: .tight, align: .center, wrap: true) {
                    ui.MenuButton(
                        if t.eq_preset == "voice" {
                            std.say("EQ: Voice")
                        } else if t.eq_preset == "music_bed" {
                            std.say("EQ: Music bed")
                        } else if t.eq_preset == "broadcast" {
                            std.say("EQ: Broadcast")
                        } else { std.say("EQ: Flat") },
                        icon: .activity,
                    ) {
                        ui.MenuItem(
                            std.say("Flat"),
                            checked: t.eq_preset == "" or t.eq_preset == "flat",
                        ) {
                            on choose: set_track_eq(t, "flat")
                        }
                        ui.MenuItem(std.say("Voice"), checked: t.eq_preset == "voice") {
                            on choose: set_track_eq(t, "voice")
                        }
                        ui.MenuItem(std.say("Music bed"), checked: t.eq_preset == "music_bed") {
                            on choose: set_track_eq(t, "music_bed")
                        }
                        ui.MenuItem(std.say("Broadcast"), checked: t.eq_preset == "broadcast") {
                            on choose: set_track_eq(t, "broadcast")
                        }
                    }
                    ui.Toggle(shown: t.ducking, label: std.say("Auto-duck")) {
                        on check(on): set_track_ducking(t, on)
                    }
                    ui.Button(std.say("Reset the level and pan"), icon: .rotate_ccw) {
                        on press: reset_mix(t)
                    }
                }
            }
        }
    }
}

/// Keyboard shortcuts reference dialog.
view shortcuts_help(help_open: State<Bool>) {
    ui.ModalDialog(
        title: std.say("Keyboard shortcuts"),
        icon: .circle_help,
        open: help_open,
        secondary: std.say("Close"),
    ) {
        on act_secondary: set(help_open, false)
        on dismiss: set(help_open, false)
        stack(gap: .related, padding: .related) {
            ui.Text(std.say("Transport"), role: .heading)
            ui.KeyHints {
                ui.KeyHint(["Space"], std.say("Play or pause"))
                ui.KeyHint(["J, K, L"], std.say("Shuttle backwards, pause, shuttle forwards"))
                ui.KeyHint(["Left, Right"], std.say("Step one frame (or nudge selected clip)"))
                ui.KeyHint(["Shift+Left, Shift+Right"], std.say("Step or nudge one second"))
                ui.KeyHint(["Home, End"], std.say("Jump to start or end"))
                ui.KeyHint(["Ctrl+G"], std.say("Go to timecode"))
            }
            ui.Text(std.say("Editing"), role: .heading)
            ui.KeyHints {
                ui.KeyHint(["S, B"], std.say("Split at playhead"))
                ui.KeyHint(["I, O"], std.say("Trim selected clip start or end to playhead"))
                ui.KeyHint(
                    ["Shift+I, Shift+O, Shift+X"],
                    std.say("Set or clear render in/out range"),
                )
                ui.KeyHint(
                    ["Delete, Shift+Delete"],
                    std.say("Delete or ripple delete selected clips"),
                )
                ui.KeyHint(
                    ["Ctrl+C, Ctrl+X, Ctrl+V, Ctrl+D"],
                    std.say("Copy, cut, paste, duplicate"),
                )
                ui.KeyHint(["M, , , ."], std.say("Add marker, jump to previous or next marker"))
                ui.KeyHint(["T"], std.say("Add title at playhead"))
                ui.KeyHint(["-, =, Z"], std.say("Zoom out, zoom in, fit timeline"))
                ui.KeyHint(["Ctrl+O, Ctrl+E"], std.say("Import media, open export"))
            }
        }
    }
}

/// Other members at work in the cut, as presence reports them: where each plays from, in the
/// timeline's own units. The timeline draws them; the view only hands them where they are.
fn timeline_peers(p: Project) -> List<ui.SpotPeer> {
    spots(p)
        .map(
            s -> .peer(who: s.who, x: s.x, y: 0.0, sx: s.sx, sy: s.sy, wide: s.wide, tall: s.tall),
        )
}

/// What the window shows: the cut it has open, else the first there is.
fn shown_project(e: Editor) -> Option<Project> {
    if let open = e.open { .some(open) } else { e.projects.first() }
}

fn percent(p: Project) -> Int {
    if p.job_total <= 0 {
        return 0
    }
    (p.job_done * 100 / p.job_total).clamp(0, 100)
}

/// The inspector: the clip chosen, else the source, else nothing.
template view inspector(
    p: Project,
    clip: Option<Clip>,
    media: Option<Media>,
    tab: State<Text>,
    resolution: State<Text>,
    container: State<Text>,
    rate: State<Text>,
    playhead: State<Float>,
    playing: Bool,
    curve_channel: State<Text>,
) {
    if let c = clip {
        ui.ToggleGroup(
            selected: if tab == "clip" {
                0
            } else if tab == "look" or tab == "pick" {
                1
            } else if tab == "effects" { 2 } else { 3 },
        ) {
            ui.Segment(std.say("Clip")) {
                on press: set(tab, "clip")
            }
            ui.Segment(std.say("Color")) {
                on press: set(tab, "look")
            }
            ui.Segment(std.say("Effects")) {
                on press: set(tab, "effects")
            }
            ui.Segment(std.say("Animate")) {
                on press: set(tab, "animate")
            }
        }
        if tab == "clip" {
            ui.TextInput(bind: c.name, placeholder: std.say("Name"))
            ui.Slider(
                bind: c.opacity,
                label: std.say("Opacity"),
                min: 0.0,
                max: 1.0,
                step: 0.01,
                shows_value: true,
            ) {
                on change(v): set_look(c, .opacity, v)
            }
            ui.Slider(
                bind: c.volume,
                label: std.say("Volume"),
                min: 0.0,
                max: 2.0,
                step: 0.02,
                shows_value: true,
            ) {
                on change(v): set_look(c, .volume, v)
            }
            ui.Slider(
                bind: c.pan,
                label: std.say("Pan"),
                min: -1.0,
                max: 1.0,
                step: 0.05,
                shows_value: true,
            ) {
                on change(v): set_look(c, .pan, v)
            }
            ui.Section(std.say("Speed")) {
                ui.Slider(
                    bind: c.speed_rate,
                    label: std.say("Speed"),
                    min: 0.25,
                    max: 8.0,
                    step: 0.05,
                    shows_value: true,
                ) {
                    on change(v): set_look(c, .speed, v)
                }
                row(gap: .tight, wrap: true) {
                    ui.Chip("0.25×", selected: (c.speed_rate - 0.25).abs() < 0.01) {
                        on press: set_speed(c, 0.25)
                    }
                    ui.Chip("0.5×", selected: (c.speed_rate - 0.5).abs() < 0.01) {
                        on press: set_speed(c, 0.5)
                    }
                    ui.Chip("1×", selected: (c.speed_rate - 1.0).abs() < 0.01) {
                        on press: normal_speed(c)
                    }
                    ui.Chip("2×", selected: (c.speed_rate - 2.0).abs() < 0.01) {
                        on press: set_speed(c, 2.0)
                    }
                    ui.Chip("4×", selected: (c.speed_rate - 4.0).abs() < 0.01) {
                        on press: set_speed(c, 4.0)
                    }
                    ui.Chip("8×", selected: (c.speed_rate - 8.0).abs() < 0.01) {
                        on press: set_speed(c, 8.0)
                    }
                }
                row(gap: .tight, align: .center, wrap: true) {
                    ui.Toggle(bind: c.reverse, label: std.say("Play it backwards")) {
                        on check(on): set_reverse(c, on)
                    }
                    ui.Button(std.say("Freeze frame"), icon: .pause) {
                        on press: freeze_frame(p, c, playhead)
                    }
                }
            }
            ui.Slider(
                bind: c.fade_in,
                label: std.say("Fade in, seconds"),
                min: 0.0,
                max: 5.0,
                step: 0.1,
                shows_value: true,
            ) {
                on change(v): set_look(c, .fade_in, v)
            }
            ui.Slider(
                bind: c.fade_out,
                label: std.say("Fade out, seconds"),
                min: 0.0,
                max: 5.0,
                step: 0.1,
                shows_value: true,
            ) {
                on change(v): set_look(c, .fade_out, v)
            }
            row(gap: .tight, align: .center, wrap: true) {
                ui.MenuButton(std.say("Transition"), icon: .arrow_right) {
                    ui.MenuItem(std.say("Cut"), checked: c.transition == "") {
                        on choose: set_transition(c, "", 0.0)
                    }
                    ui.MenuItem(std.say("Dissolve"), checked: c.transition == "dissolve") {
                        on choose: set_transition(c, "dissolve", 0.6)
                    }
                    ui.MenuItem(std.say("Fade in"), checked: c.transition == "fade") {
                        on choose: set_transition(c, "fade", 0.6)
                    }
                    ui.MenuItem(std.say("Dip to black"), checked: c.transition == "dip") {
                        on choose: set_transition(c, "dip", 0.6)
                    }
                    ui.MenuItem(std.say("Dip to white"), checked: c.transition == "dip_white") {
                        on choose: set_transition(c, "dip_white", 0.6)
                    }
                    ui.MenuItem(std.say("Wipe left"), checked: c.transition == "wipe") {
                        on choose: set_transition(c, "wipe", 0.6)
                    }
                    ui.MenuItem(std.say("Wipe right"), checked: c.transition == "wipe_right") {
                        on choose: set_transition(c, "wipe_right", 0.6)
                    }
                    ui.MenuItem(std.say("Wipe up"), checked: c.transition == "wipe_up") {
                        on choose: set_transition(c, "wipe_up", 0.6)
                    }
                    ui.MenuItem(std.say("Wipe down"), checked: c.transition == "wipe_down") {
                        on choose: set_transition(c, "wipe_down", 0.6)
                    }
                    ui.MenuItem(std.say("Slide left"), checked: c.transition == "slide_left") {
                        on choose: set_transition(c, "slide_left", 0.5)
                    }
                    ui.MenuItem(std.say("Slide right"), checked: c.transition == "slide_right") {
                        on choose: set_transition(c, "slide_right", 0.5)
                    }
                    ui.MenuItem(std.say("Zoom in"), checked: c.transition == "zoom") {
                        on choose: set_transition(c, "zoom", 0.5)
                    }
                }
                if c.transition != "" {
                    ui.Slider(
                        bind: c.transition_duration,
                        label: std.say("Transition, seconds"),
                        min: 0.05,
                        max: 5.0,
                        step: 0.05,
                        shows_value: true,
                    ) {
                        on change(v): set_look(c, .transition_duration, v)
                    }
                }
                ui.Button(std.say("Match {c.media.name}"), icon: .crop) {
                    on press: adopt_format(p, c.media)
                }
                if c.link == "" {
                    ui.Button(std.say("Split the sound"), icon: .music) {
                        on press: split_audio(p, c)
                    }
                } else if c.link_follows {
                    ui.Button(std.say("Unlink"), icon: .unlink) {
                        on press: unlink_clip(c)
                    }
                }
                ui.Button(std.say("Marker here"), icon: .flag) {
                    on press: add_marker(p, playhead)
                }
            }
            if let s = editor.playing {
                if let out = s.outputs.find(x -> x.device != "") {
                    ui.LevelMeter(
                        source: out.device,
                        output: true,
                        running: playing,
                        label: std.say("Sound level"),
                    )
                }
            }
        } else if tab == "look" or tab == "pick" {
            ui.Section(std.say("Look presets")) {
                row(gap: .tight, wrap: true) {
                    ui.Chip(std.say("Neutral")) {
                        on press: apply_look_preset(c, "neutral")
                    }
                    ui.Chip(std.say("Film")) {
                        on press: apply_look_preset(c, "film")
                    }
                    ui.Chip(std.say("Bauhaus")) {
                        on press: apply_look_preset(c, "bauhaus")
                    }
                    ui.Chip(std.say("Warm")) {
                        on press: apply_look_preset(c, "warm")
                    }
                    ui.Chip(std.say("Cool")) {
                        on press: apply_look_preset(c, "cool")
                    }
                    ui.Chip(std.say("Monochrome")) {
                        on press: apply_look_preset(c, "monochrome")
                    }
                }
            }
            ui.Slider(
                bind: c.exposure,
                label: std.say("Exposure"),
                min: 0.0,
                max: 1.0,
                step: 0.01,
                shows_value: true,
            ) {
                on change(v): set_look(c, .exposure, v)
            }
            ui.Slider(
                bind: c.brightness,
                label: std.say("Brightness"),
                min: 0.0,
                max: 1.0,
                step: 0.01,
                shows_value: true,
            ) {
                on change(v): set_look(c, .brightness, v)
            }
            ui.Slider(
                bind: c.contrast,
                label: std.say("Contrast"),
                min: 0.0,
                max: 1.0,
                step: 0.01,
                shows_value: true,
            ) {
                on change(v): set_look(c, .contrast, v)
            }
            ui.Slider(
                bind: c.saturation,
                label: std.say("Saturation"),
                min: 0.0,
                max: 1.0,
                step: 0.01,
                shows_value: true,
            ) {
                on change(v): set_look(c, .saturation, v)
            }
            ui.Slider(
                bind: c.temperature,
                label: std.say("Temperature"),
                min: 0.0,
                max: 1.0,
                step: 0.01,
                shows_value: true,
            ) {
                on change(v): set_look(c, .temperature, v)
            }
            ui.Slider(
                bind: c.tint,
                label: std.say("Tint"),
                min: 0.0,
                max: 1.0,
                step: 0.01,
                shows_value: true,
            ) {
                on change(v): set_look(c, .tint, v)
            }
            ui.Slider(
                bind: c.highlights,
                label: std.say("Highlights"),
                min: 0.0,
                max: 1.0,
                step: 0.01,
                shows_value: true,
            ) {
                on change(v): set_look(c, .highlights, v)
            }
            ui.Slider(
                bind: c.shadows,
                label: std.say("Shadows"),
                min: 0.0,
                max: 1.0,
                step: 0.01,
                shows_value: true,
            ) {
                on change(v): set_look(c, .shadows, v)
            }
            ui.Slider(
                bind: c.vignette,
                label: std.say("Vignette"),
                min: 0.0,
                max: 1.0,
                step: 0.01,
                shows_value: true,
            ) {
                on change(v): set_look(c, .vignette, v)
            }
            // The tone curve: one channel at a time, drawn as the picture gets it. A point
            // put where the curve should bend, dragged to bend it, and let go outside the box
            // to take it off again; the straight line is what a clip with no curve takes.
            ui.Section(std.say("Curves")) {
                ui.ToggleGroup(
                    selected: if curve_channel == "red" {
                        1
                    } else if curve_channel == "green" {
                        2
                    } else if curve_channel == "blue" { 3 } else { 0 },
                ) {
                    ui.Segment(std.say("All")) {
                        on press: set(curve_channel, "master")
                    }
                    ui.Segment(std.say("Red")) {
                        on press: set(curve_channel, "red")
                    }
                    ui.Segment(std.say("Green")) {
                        on press: set(curve_channel, "green")
                    }
                    ui.Segment(std.say("Blue")) {
                        on press: set(curve_channel, "blue")
                    }
                }
                ui.CurveEditor(
                    points: curve_points(c, curve_channel),
                    label: std.say("The {curve_channel} curve"),
                ) {
                    on change(points: List<Float>): set_curve(c, curve_channel, points)
                }
                ui.Slider(
                    bind: c.curve_mix,
                    label: std.say("How much of the curve"),
                    min: 0.0,
                    max: 1.0,
                    step: 0.01,
                    shows_value: true,
                ) {
                    on change(v): set_curve_mix(c, v)
                }
                ui.Button(std.say("Reset the curve"), icon: .rotate_ccw) {
                    on press: reset_curve(c, curve_channel)
                }
            }
            ui.Slider(
                bind: c.scale_x,
                label: std.say("Width"),
                min: 0.1,
                max: 3.0,
                step: 0.01,
                shows_value: true,
            ) {
                on change(v): set_look(c, .scale_x, v)
            }
            ui.Slider(
                bind: c.scale_y,
                label: std.say("Height"),
                min: 0.1,
                max: 3.0,
                step: 0.01,
                shows_value: true,
            ) {
                on change(v): set_look(c, .scale_y, v)
            }
            ui.Slider(
                bind: c.pos_x,
                label: std.say("Across"),
                min: -1.0,
                max: 1.0,
                step: 0.01,
                shows_value: true,
            ) {
                on change(v): set_look(c, .pos_x, v)
            }
            ui.Slider(
                bind: c.pos_y,
                label: std.say("Up and down"),
                min: -1.0,
                max: 1.0,
                step: 0.01,
                shows_value: true,
            ) {
                on change(v): set_look(c, .pos_y, v)
            }
            ui.Slider(
                bind: c.rotation,
                label: std.say("Turn, degrees"),
                min: -180.0,
                max: 180.0,
                step: 1.0,
                shows_value: true,
            ) {
                on change(v): set_look(c, .rotation, v)
            }
            // Where a clip is pinned: the corner, edge or middle that scaling and turning go
            // around. Nine places, chosen as a grid, because anything else is a picture drawn
            // off its own frame.
            ui.Section(std.say("Anchor")) {
                ui.Text(
                    std.say("Width, height and turning go around this point of the picture"),
                    role: .caption,
                    secondary: true,
                )
                ui.ToggleGroup(selected: anchor_row(c, 0)) {
                    ui.Segment(std.say("Top left")) {
                        on press: set_anchor(c, 0.0, 0.0)
                    }
                    ui.Segment(std.say("Top")) {
                        on press: set_anchor(c, 0.5, 0.0)
                    }
                    ui.Segment(std.say("Top right")) {
                        on press: set_anchor(c, 1.0, 0.0)
                    }
                }
                ui.ToggleGroup(selected: anchor_row(c, 1)) {
                    ui.Segment(std.say("Left")) {
                        on press: set_anchor(c, 0.0, 0.5)
                    }
                    ui.Segment(std.say("Centre")) {
                        on press: set_anchor(c, 0.5, 0.5)
                    }
                    ui.Segment(std.say("Right")) {
                        on press: set_anchor(c, 1.0, 0.5)
                    }
                }
                ui.ToggleGroup(selected: anchor_row(c, 2)) {
                    ui.Segment(std.say("Bottom left")) {
                        on press: set_anchor(c, 0.0, 1.0)
                    }
                    ui.Segment(std.say("Bottom")) {
                        on press: set_anchor(c, 0.5, 1.0)
                    }
                    ui.Segment(std.say("Bottom right")) {
                        on press: set_anchor(c, 1.0, 1.0)
                    }
                }
            }
            ui.Section(std.say("Crop")) {
                ui.Slider(
                    bind: c.crop_left,
                    label: std.say("From the left"),
                    min: 0.0,
                    max: 0.9,
                    step: 0.01,
                    shows_value: true,
                ) {
                    on change(v): set_look(c, .crop_left, v)
                }
                ui.Slider(
                    bind: c.crop_right,
                    label: std.say("From the right"),
                    min: 0.0,
                    max: 0.9,
                    step: 0.01,
                    shows_value: true,
                ) {
                    on change(v): set_look(c, .crop_right, v)
                }
                ui.Slider(
                    bind: c.crop_top,
                    label: std.say("From the top"),
                    min: 0.0,
                    max: 0.9,
                    step: 0.01,
                    shows_value: true,
                ) {
                    on change(v): set_look(c, .crop_top, v)
                }
                ui.Slider(
                    bind: c.crop_bottom,
                    label: std.say("From the bottom"),
                    min: 0.0,
                    max: 0.9,
                    step: 0.01,
                    shows_value: true,
                ) {
                    on change(v): set_look(c, .crop_bottom, v)
                }
                ui.Slider(
                    bind: c.corner_radius,
                    label: std.say("Corner radius"),
                    min: 0.0,
                    max: 0.25,
                    step: 0.005,
                    shows_value: true,
                ) {
                    on change(v): set_look(c, .corner_radius, v)
                }
                ui.Slider(
                    bind: c.shadow_opacity,
                    label: std.say("Elevation shadow"),
                    min: 0.0,
                    max: 1.0,
                    step: 0.02,
                    shows_value: true,
                ) {
                    on change(v): set_look(c, .shadow_opacity, v)
                }
                ui.Slider(
                    bind: c.border_width,
                    label: std.say("Hairline border"),
                    min: 0.0,
                    max: 0.01,
                    step: 0.0005,
                    shows_value: true,
                ) {
                    on change(v): set_look(c, .border_width, v)
                }
                // The way back: the picture as the source comes, filling what the frame gives
                // it. Offered only where there is something to take back.
                ui.Button(std.say("Fill frame"), icon: .maximize) {
                    on press: fill_frame(c)
                }
            }
            ui.Toggle(bind: c.key_enabled, label: std.say("Remove a colour"))
            row(gap: .tight, align: .center, wrap: true) {
                ui.MenuButton(std.say("Screen colour"), icon: .palette) {
                    ui.MenuItem(
                        std.say("Green"),
                        checked: c.key_green > c.key_red and c.key_green > c.key_blue,
                    ) {
                        on choose: key_colour(c, 0.06, 0.72, 0.2)
                    }
                    ui.MenuItem(
                        std.say("Blue"),
                        checked: c.key_blue > c.key_green and c.key_blue > c.key_red,
                    ) {
                        on choose: key_colour(c, 0.06, 0.22, 0.72)
                    }
                    ui.MenuItem(
                        std.say("Magenta"),
                        checked: c.key_red > c.key_green and c.key_blue > c.key_green,
                    ) {
                        on choose: key_colour(c, 0.72, 0.06, 0.55)
                    }
                }
                ui.Button(std.say("Pick from the frame"), icon: .pipette) {
                    on press: set(tab, "pick")
                }
            }
            if tab == "pick" {
                ui.Text(
                    std.say("Drag across the picture where the colour is"),
                    role: .caption,
                    secondary: true,
                )
                ui.Drawing(
                    [ui.Shape.rect(x: 0.0, y: 0.0, w: 1.0, h: 1.0, fill: .some(.track))],
                    meaning: .decoration,
                    label: .some(std.say("Pick a colour from the frame")),
                    height: .some(56.0),
                    motion: .still,
                ) {
                    on drag_end(x, y): sample_key(p, c, playhead, x, y).then(set(tab, "look"))
                }
            }
            if c.key_enabled {
                ui.Slider(
                    bind: c.key_tolerance,
                    label: std.say("How much of it"),
                    min: 0.0,
                    max: 1.0,
                    step: 0.01,
                    shows_value: true,
                ) {
                    on change(v): set_look(c, .key_tolerance, v)
                }
                ui.Slider(
                    bind: c.key_softness,
                    label: std.say("Soft edge"),
                    min: 0.0,
                    max: 1.0,
                    step: 0.01,
                    shows_value: true,
                ) {
                    on change(v): set_look(c, .key_softness, v)
                }
                ui.Slider(
                    bind: c.key_spill,
                    label: std.say("Take the tint away"),
                    min: 0.0,
                    max: 1.0,
                    step: 0.01,
                    shows_value: true,
                ) {
                    on change(v): set_look(c, .key_spill, v)
                }
            }
            // A shape that limits where the clip shows, and how soft its edge is.
            ui.Section(std.say("Mask")) {
                ui.MenuButton(std.say("Shape"), icon: .layers) {
                    ui.MenuItem(std.say("Off"), checked: c.mask_shape == "") {
                        on choose: set_mask(c, "off")
                    }
                    ui.MenuItem(std.say("Rectangle"), checked: c.mask_shape == "rect") {
                        on choose: set_mask(c, "rect")
                    }
                    ui.MenuItem(std.say("Ellipse"), checked: c.mask_shape == "ellipse") {
                        on choose: set_mask(c, "ellipse")
                    }
                }
                if c.mask_shape != "" {
                    ui.Toggle(shown: c.mask_invert, label: std.say("Keep the outside")) {
                        on check(on): invert_mask(c, on)
                    }
                    ui.Button(std.say("Fit it to the picture"), icon: .crop) {
                        on press: fit_mask(c)
                    }
                    ui.Slider(
                        bind: c.mask_x,
                        label: std.say("Centre across"),
                        min: -1.0,
                        max: 1.0,
                        step: 0.01,
                        shows_value: true,
                    ) {
                        on change(v): set_look(c, .mask_x, v)
                    }
                    ui.Slider(
                        bind: c.mask_y,
                        label: std.say("Centre up and down"),
                        min: -1.0,
                        max: 1.0,
                        step: 0.01,
                        shows_value: true,
                    ) {
                        on change(v): set_look(c, .mask_y, v)
                    }
                    ui.Slider(
                        bind: c.mask_w,
                        label: std.say("Mask width"),
                        min: 0.01,
                        max: 2.0,
                        step: 0.01,
                        shows_value: true,
                    ) {
                        on change(v): set_look(c, .mask_w, v)
                    }
                    ui.Slider(
                        bind: c.mask_h,
                        label: std.say("Mask height"),
                        min: 0.01,
                        max: 2.0,
                        step: 0.01,
                        shows_value: true,
                    ) {
                        on change(v): set_look(c, .mask_h, v)
                    }
                    ui.Slider(
                        bind: c.mask_rotation,
                        label: std.say("Mask turn, degrees"),
                        min: -180.0,
                        max: 180.0,
                        step: 1.0,
                        shows_value: true,
                    ) {
                        on change(v): set_look(c, .mask_rotation, v)
                    }
                    ui.Slider(
                        bind: c.mask_feather,
                        label: std.say("Mask feather"),
                        min: 0.0,
                        max: 1.0,
                        step: 0.01,
                        shows_value: true,
                    ) {
                        on change(v): set_look(c, .mask_feather, v)
                    }
                }
            }
            // The clip's frames, as the engine drew them.
            ui.Section(std.say("Frames")) {
                if c.strips.is_empty() {
                    ui.Button(std.say("Draw the filmstrip"), icon: .film) {
                        on press: filmstrip(p, c)
                    }
                } else {
                    row(gap: .tight, wrap: true) {
                        for strip in c.strips {
                            if strip != "" {
                                ui.Image(
                                    strip,
                                    alt: c.name,
                                    fit: .cover,
                                    aspect: 16.0 / 9.0,
                                    min: 4rem,
                                    max: 8rem,
                                )
                            }
                        }
                    }
                }
            }
        } else if tab == "effects" {
            ui.MenuButton(std.say("Add an effect"), icon: .plus) {
                ui.MenuItem(std.say("Gaussian blur")) {
                    on choose: add_effect(c, "Blur")
                }
                ui.MenuItem(std.say("Sharpen")) {
                    on choose: add_effect(c, "Sharpen")
                }
                ui.MenuItem(std.say("Drop shadow")) {
                    on choose: add_effect(c, "DropShadow")
                }
                ui.MenuItem(std.say("Luma key")) {
                    on choose: add_effect(c, "LumaKey")
                }
                ui.MenuItem(std.say("Grayscale")) {
                    on choose: add_effect(c, "Grayscale")
                }
                ui.MenuItem(std.say("Sepia")) {
                    on choose: add_effect(c, "Sepia")
                }
                ui.MenuItem(std.say("Invert")) {
                    on choose: add_effect(c, "Invert")
                }
                ui.MenuItem(std.say("Warm")) {
                    on choose: add_effect(c, "Warm")
                }
                ui.MenuItem(std.say("Cool")) {
                    on choose: add_effect(c, "Cool")
                }
                ui.MenuItem(std.say("Vignette")) {
                    on choose: add_effect(c, "Vignette")
                }
            }
            if c.effects.is_empty() {
                ui.Text(
                    std.say("This clip has no effect of its own"),
                    role: .caption,
                    secondary: true,
                )
            }
            for effect in c.effects {
                row(gap: .tight, align: .center) {
                    ui.Text(effect.form, role: .body)
                    ui.Slider(
                        bind: effect.amount,
                        label: std.say("Amount"),
                        min: 0.0,
                        max: 1.0,
                        step: 0.01,
                        shows_value: true,
                    ) {
                        on change(v): set_effect(c, effect, v)
                    }
                    ui.Button(
                        "",
                        icon: .chevron_up,
                        icon_only: true,
                        accessible_name: std.say("Move {effect.form} earlier"),
                    ) {
                        on press: move_effect(c, effect, true)
                    }
                    ui.Button(
                        "",
                        icon: .chevron_down,
                        icon_only: true,
                        accessible_name: std.say("Move {effect.form} later"),
                    ) {
                        on press: move_effect(c, effect, false)
                    }
                    ui.Button(
                        "",
                        icon: .trash_2,
                        icon_only: true,
                        accessible_name: std.say("Remove {effect.form}"),
                    ) {
                        on press: remove_effect(c, effect)
                    }
                }
            }
            if not c.effects.is_empty() {
                ui.Button(std.say("Remove every effect"), icon: .x) {
                    on press: clear_effects(c)
                }
            }
        } else {
            ui.Section(std.say("Animation presets")) {
                row(gap: .tight, wrap: true) {
                    ui.Chip(std.say("Pop-in")) {
                        on press: apply_animation_preset(c, "pop_in")
                    }
                    ui.Chip(std.say("Slide-in")) {
                        on press: apply_animation_preset(c, "slide_in")
                    }
                    ui.Chip(std.say("Zoom-in")) {
                        on press: apply_animation_preset(c, "zoom_in")
                    }
                    ui.Chip(std.say("Fade")) {
                        on press: apply_animation_preset(c, "fade")
                    }
                    ui.Chip(std.say("Ken Burns")) {
                        on press: apply_animation_preset(c, "ken_burns")
                    }
                    ui.Chip(std.say("Wipe")) {
                        on press: apply_animation_preset(c, "wipe")
                    }
                    ui.Chip(std.say("Lower-third")) {
                        on press: apply_animation_preset(c, "lower_third")
                    }
                    ui.Chip(std.say("Window reveal")) {
                        on press: apply_animation_preset(c, "window_reveal")
                    }
                    ui.Chip(std.say("Window focus")) {
                        on press: apply_animation_preset(c, "window_focus")
                    }
                    ui.Chip(std.say("Title rise")) {
                        on press: apply_animation_preset(c, "title_rise")
                    }
                    ui.Chip(std.say("Card stack")) {
                        on press: apply_animation_preset(c, "card_stack")
                    }
                    ui.Chip(std.say("3D Hero")) {
                        on press: apply_animation_preset(c, "hero_3d")
                    }
                    if not c.keys.is_empty() {
                        ui.Chip(std.say("Clear animation")) {
                            on press: apply_animation_preset(c, "clear")
                        }
                    }
                }
            }
            ui.Section(std.say("Keys")) {
                ui.MenuButton(std.say("Key a field here"), icon: .circle_dot) {
                    ui.MenuItem(std.say("Opacity")) {
                        on choose: key_at(c, playhead, "opacity", "ease_out")
                    }
                    ui.MenuItem(std.say("Across")) {
                        on choose: key_at(c, playhead, "pos_x", "ease_out_expo")
                    }
                    ui.MenuItem(std.say("Up and down")) {
                        on choose: key_at(c, playhead, "pos_y", "ease_out_expo")
                    }
                    ui.MenuItem(std.say("Width")) {
                        on choose: key_at(c, playhead, "scale_x", "spring")
                    }
                    ui.MenuItem(std.say("Height")) {
                        on choose: key_at(c, playhead, "scale_y", "spring")
                    }
                    ui.MenuItem(std.say("Turn")) {
                        on choose: key_at(c, playhead, "rotation", "ease_in_out")
                    }
                    ui.MenuItem(std.say("Corner radius")) {
                        on choose: key_at(c, playhead, "corner_radius", "ease_out")
                    }
                    ui.MenuItem(std.say("Elevation shadow")) {
                        on choose: key_at(c, playhead, "shadow_opacity", "ease_out")
                    }
                    ui.MenuItem(std.say("Exposure")) {
                        on choose: key_at(c, playhead, "exposure", "ease")
                    }
                    ui.MenuItem(std.say("Saturation")) {
                        on choose: key_at(c, playhead, "saturation", "ease")
                    }
                    ui.MenuItem(std.say("Volume")) {
                        on choose: key_at(c, playhead, "volume", "linear")
                    }
                    ui.MenuItem(std.say("Pan")) {
                        on choose: key_at(c, playhead, "pan", "linear")
                    }
                    ui.MenuItem(std.say("Mask width")) {
                        on choose: key_at(c, playhead, "mask_w", "cubic_bezier")
                    }
                }
                if c.keys.is_empty() {
                    ui.Text(
                        std.say("This clip holds one value all the way through"),
                        role: .caption,
                        secondary: true,
                    )
                }
                for k in c.keys.sort_by(x -> x.t) {
                    row(gap: .tight, align: .center) {
                        ui.Text(k.param, role: .body)
                        ui.Text(clock(k.t), role: .caption, numeric: true)
                        ui.MenuButton(interp_words(k.interp), icon: .activity) {
                            ui.MenuItem(std.say("Linear"), checked: k.interp == "linear") {
                                on choose: set_interp(k, "linear")
                            }
                            ui.MenuItem(std.say("Hold"), checked: k.interp == "hold") {
                                on choose: set_interp(k, "hold")
                            }
                            ui.MenuItem(std.say("Ease"), checked: k.interp == "ease") {
                                on choose: set_interp(k, "ease")
                            }
                            ui.MenuItem(std.say("Ease in"), checked: k.interp == "ease_in") {
                                on choose: set_interp(k, "ease_in")
                            }
                            ui.MenuItem(std.say("Ease out"), checked: k.interp == "ease_out") {
                                on choose: set_interp(k, "ease_out")
                            }
                            ui.MenuItem(
                                std.say("Ease in & out"),
                                checked: k.interp == "ease_in_out",
                            ) {
                                on choose: set_interp(k, "ease_in_out")
                            }
                            ui.MenuItem(
                                std.say("Ease out expo"),
                                checked: k.interp == "ease_out_expo",
                            ) {
                                on choose: set_interp(k, "ease_out_expo")
                            }
                            ui.MenuItem(std.say("Spring"), checked: k.interp == "spring") {
                                on choose: set_interp(k, "spring")
                            }
                            ui.MenuItem(
                                std.say("Cubic bezier"),
                                checked: k.interp == "cubic_bezier",
                            ) {
                                on choose: set_interp(k, "cubic_bezier")
                            }
                        }
                        ui.Button(
                            "",
                            icon: .trash_2,
                            icon_only: true,
                            accessible_name: std.say("Remove the key"),
                        ) {
                            on press: unkey(c, k)
                        }
                    }
                }
            }
        }
    } else if let m = media {
        ui.TextInput(bind: m.name, placeholder: std.say("Media name"), title: true)
        ui.Text(form_words(m.form), role: .caption, secondary: true)
        if m.form == .title {
            ui.TextInput(bind: m.words, placeholder: std.say("Words"), lines: 3) {
                on submit(words): set_words(m, words)
            }
            ui.Slider(
                bind: m.size,
                label: std.say("Size"),
                min: 0.02,
                max: 0.5,
                step: 0.01,
                shows_value: true,
            ) {
                on change(v): set_title_look(m, .size, v)
            }
            ui.Slider(
                bind: m.red,
                label: std.say("Red"),
                min: 0.0,
                max: 1.0,
                step: 0.01,
                shows_value: true,
            ) {
                on change(v): set_title_look(m, .red, v)
            }
            ui.Slider(
                bind: m.green,
                label: std.say("Green"),
                min: 0.0,
                max: 1.0,
                step: 0.01,
                shows_value: true,
            ) {
                on change(v): set_title_look(m, .green, v)
            }
            ui.Slider(
                bind: m.blue,
                label: std.say("Blue"),
                min: 0.0,
                max: 1.0,
                step: 0.01,
                shows_value: true,
            ) {
                on change(v): set_title_look(m, .blue, v)
            }
            ui.Slider(
                bind: m.backdrop,
                label: std.say("Backing plate"),
                min: 0.0,
                max: 1.0,
                step: 0.01,
                shows_value: true,
            ) {
                on change(v): set_title_look(m, .backdrop, v)
            }
            ui.Slider(
                bind: m.plate_padding,
                label: std.say("Plate padding"),
                min: 0.0,
                max: 0.1,
                step: 0.005,
                shows_value: true,
            ) {
                on change(v): set_title_look(m, .plate_padding, v)
            }
            ui.Slider(
                bind: m.plate_radius,
                label: std.say("Plate corner radius"),
                min: 0.0,
                max: 0.08,
                step: 0.004,
                shows_value: true,
            ) {
                on change(v): set_title_look(m, .plate_radius, v)
            }
            ui.Slider(
                bind: m.tracking,
                label: std.say("Tracking"),
                min: -0.06,
                max: 0.2,
                step: 0.005,
                shows_value: true,
            ) {
                on change(v): set_title_look(m, .tracking, v)
            }
            ui.Slider(
                bind: m.line_height,
                label: std.say("Line height"),
                min: 0.85,
                max: 2.2,
                step: 0.05,
                shows_value: true,
            ) {
                on change(v): set_title_look(m, .line_height, v)
            }
            ui.MenuButton(std.say("Font weight"), icon: .type) {
                ui.MenuItem(std.say("Regular"), checked: m.weight == 400) {
                    on choose: set_title_weight(m, 400)
                }
                ui.MenuItem(std.say("Medium"), checked: m.weight == 500) {
                    on choose: set_title_weight(m, 500)
                }
                ui.MenuItem(std.say("Semibold"), checked: m.weight == 600) {
                    on choose: set_title_weight(m, 600)
                }
                ui.MenuItem(std.say("Bold"), checked: m.weight == 700 or m.weight == 0 and m.bold) {
                    on choose: set_title_weight(m, 700)
                }
            }
            ui.Toggle(bind: m.bold, label: std.say("Bold")) {
                on check(on): set_title_style(m, on, m.italic)
            }
            ui.Toggle(bind: m.italic, label: std.say("Italic")) {
                on check(style): set_title_style(m, m.bold, style)
            }
            ui.MenuButton(std.say("Lines"), icon: .align_justify) {
                ui.MenuItem(std.say("Left"), checked: m.align == .left) {
                    on choose: set_align(m, .left)
                }
                ui.MenuItem(std.say("Centre"), checked: m.align == .centre) {
                    on choose: set_align(m, .centre)
                }
                ui.MenuItem(std.say("Right"), checked: m.align == .right) {
                    on choose: set_align(m, .right)
                }
            }
            // The faces this device sets text in, with the system's own sans at the head so
            // there is always a way back to it.
            ui.MenuButton(font_words(m), icon: .type) {
                // Every family is shown in itself, so the person chooses by reading it.
                ui.MenuItem(std.say("System sans"), checked: m.font == "", sample: "") {
                    on choose: set_font(m, "")
                }
                for family in fonts() {
                    ui.MenuItem(family, checked: m.font == family, sample: family) {
                        on choose: set_font(m, family)
                    }
                }
            }
        } else if m.form == .shape {
            ui.MenuButton(std.say("Geometry"), icon: .layers) {
                ui.MenuItem(std.say("Rectangle"), checked: m.shape_kind == "rect") {
                    on choose: set_shape_kind(m, "rect")
                }
                ui.MenuItem(std.say("Circle"), checked: m.shape_kind == "circle") {
                    on choose: set_shape_kind(m, "circle")
                }
                ui.MenuItem(std.say("Triangle"), checked: m.shape_kind == "triangle") {
                    on choose: set_shape_kind(m, "triangle")
                }
                ui.MenuItem(std.say("Pill"), checked: m.shape_kind == "pill") {
                    on choose: set_shape_kind(m, "pill")
                }
                ui.MenuItem(std.say("Bar"), checked: m.shape_kind == "bar") {
                    on choose: set_shape_kind(m, "bar")
                }
                ui.MenuItem(std.say("Ring"), checked: m.shape_kind == "ring") {
                    on choose: set_shape_kind(m, "ring")
                }
            }
            ui.Slider(
                bind: m.red,
                label: std.say("Red"),
                min: 0.0,
                max: 1.0,
                step: 0.01,
                shows_value: true,
            ) {
                on change(v): set_title_look(m, .red, v)
            }
            ui.Slider(
                bind: m.green,
                label: std.say("Green"),
                min: 0.0,
                max: 1.0,
                step: 0.01,
                shows_value: true,
            ) {
                on change(v): set_title_look(m, .green, v)
            }
            ui.Slider(
                bind: m.blue,
                label: std.say("Blue"),
                min: 0.0,
                max: 1.0,
                step: 0.01,
                shows_value: true,
            ) {
                on change(v): set_title_look(m, .blue, v)
            }
            ui.Slider(
                bind: m.alpha,
                label: std.say("Opacity"),
                min: 0.0,
                max: 1.0,
                step: 0.01,
                shows_value: true,
            ) {
                on change(v): set_title_look(m, .alpha, v)
            }
            ui.Slider(
                bind: m.plate_radius,
                label: std.say("Corner radius"),
                min: 0.0,
                max: 0.5,
                step: 0.01,
                shows_value: true,
            ) {
                on change(v): set_title_look(m, .plate_radius, v)
            }
            ui.Slider(
                bind: m.stroke_width,
                label: std.say("Stroke width"),
                min: 0.0,
                max: 0.05,
                step: 0.002,
                shows_value: true,
            ) {
                on change(v): set_title_look(m, .stroke_width, v)
            }
        } else {
            if m.missing {
                ui.Text(
                    std.say(
                        "This device cannot read the source: it is not here, or another device holds it. Relink it to a file of its own.",
                    ),
                    role: .caption,
                    secondary: true,
                )
            }
            row(gap: .tight, align: .center, wrap: true) {
                ui.Button(std.say("Place at the playhead"), icon: .plus) {
                    on press: place_media(p, m, playhead)
                }
                ui.Button(std.say("Match {m.name}"), icon: .crop) {
                    on press: adopt_format(p, m)
                }
                ui.Button(std.say("Relink the source"), icon: .link) {
                    on press: file.choose(
                        relink(p, m),
                        accept: [
                            "video/mp4",
                            "video/quicktime",
                            "video/x-matroska",
                            "video/webm",
                            "audio/mpeg",
                            "audio/wav",
                            "image/png",
                            "image/jpeg",
                        ],
                    )
                }
                ui.Button(std.say("Check this device"), icon: .refresh) {
                    on press: refresh_source(p, m)
                }
                ui.Button(std.say("Delete the source"), icon: .trash_2) {
                    on press: delete_media(p, m)
                }
            }
            ui.Text(clock(m.duration), role: .caption, secondary: true, numeric: true)
        }
    } else {
        ui.Text(std.say("Choose a clip or a source"), role: .caption, secondary: true)
    }
}

/// The export controls: the shape, the container and the rate, then the render.
template view export_controls(
    p: Project,
    resolution: State<Text>,
    container: State<Text>,
    rate: State<Text>,
) {
    row(gap: .tight, align: .center, wrap: true) {
        ui.Dropdown(
            options: ["720", "1080", "2160", "vertical", "square"],
            bind: resolution,
            caption: std.say("Size"),
        )
        ui.Dropdown(
            options: ["mp4", "mp4_h265", "mov", "prores", "webm", "wav"],
            bind: container,
            caption: std.say("Format"),
        )
        ui.Dropdown(options: ["24", "30", "60"], bind: rate, caption: std.say("Frames"))
    }
    if p.mark_in >= 0.0 or p.mark_out >= 0.0 {
        ui.Facts {
            ui.Fact(clock(render_from(p)), label: std.say("Renders from"), icon: .arrow_right)
            ui.Fact(clock(render_to(p)), label: std.say("to"), icon: .arrow_left)
        }
    }
    let missing = missing_sources(p)
    if not missing.is_empty() {
        ui.Banner(
            std.say("This film needs sources this device does not have"),
            message: std.say(
                "{missing.join(", ")}: relink it in the bin, or export on the device that has it",
            ),
            kind: .warning,
        )
    }
    row(gap: .tight, align: .center, wrap: true) {
        if p.job != "" {
            ui.Button(std.say("Stop the render"), icon: .x) {
                on press: cancel_render(p)
            }
        } else {
            ui.Button(std.say("Render the film"), icon: .play) {
                on press: export_cut(p, resolution, container, rate.to_int() ?? 30)
            }
        }
        if p.exported != "" {
            ui.Button(std.say("Save the film"), icon: .download) {
                on press: file.save(export_file(p), name: export_name(p, p.format))
            }
        }
    }
    if p.exported != "" {
        ui.Text(export_name(p, p.format), role: .caption)
    }
}

/// A cut opened on its own: opens directly into the full Video Editor workspace.
view studio(p: Project) {
    let e = root Editor
    editor_workspace(e, p)
}

view project_row(p: Project) {
    ui.ListRow(p.name, item: p, icon: .film, meta: clock(total(p)))
}

view media_row(m: Media) {
    ui.ListRow(
        m.name,
        item: m,
        icon: if m.form == .audio {
            .music
        } else if m.form == .image { .image } else if m.form == .title { .pencil } else { .film },
        meta: if m.form == .title { std.say("Title") } else { clock(m.duration) },
    )
}
