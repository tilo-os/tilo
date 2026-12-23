//! [`VideoPlayer`] as a described component: a video surface with playback controls.

use std::collections::BTreeMap;

use media::Source;

use tilo_ui_base::{
    component::Component, component::Described, component::Event, component::Value,
};

use super::{NowPlaying, PlaybackState, PlayerSetting, PlayerSettingEvent, VideoPlayer};
use tilo_ui_base::{
    widget::DrawChild, widget::PictureInPictureAsk, widget::PictureInPictureProvider,
};

/// The speeds the settings menu offers, from a quarter to three times.
pub const PLAYBACK_RATES: [f64; 8] = [0.25, 0.5, 0.75, 1.0, 1.25, 1.5, 2.0, 3.0];

/// A video with its playback controls over it: play/pause, the scrubber, the volume, mute and
/// fullscreen. The app's player is the one truth; what the person does reaches the view as its
/// events.
///
/// The video's bytes are a camera, a capture, or the medium it names (a file or a stream),
/// which the toolkit opens on the engine its app hands in.
#[derive(Component, Default)]
#[component(name = "VideoPlayer", role = "Group", label = "title")]
pub struct VideoPlayerProps {
    /// The video's title, for assistive technology.
    pub title: Option<String>,
    /// A still shown before the first frame: a picture by its address.
    #[component(data)]
    pub poster: Option<String>,
    /// Whether it plays.
    pub playing: bool,
    /// Where it is, in seconds.
    pub position: Option<f64>,
    /// How long it is, in seconds.
    pub duration: Option<f64>,
    /// Jump here, in seconds: a one-shot control, applied when `seek_to_seq` changes, so a
    /// bookmark's jump, a restart or a jump to the end reaches the player once and the resting
    /// `position` never fights the `progress` reading.
    pub seek_to: Option<f64>,
    /// Counts the view's jumps: a number it raises each time it asks to jump.
    pub seek_to_seq: Option<i64>,
    /// Where it is stored, as a `file://` address or a URL the engine fetches.
    #[component(data)]
    pub source: Option<String>,
    /// The volume, `0..=1`.
    pub volume: Option<f64>,
    /// Whether it is muted.
    pub muted: bool,
    /// The speed it plays at, `0.25..=4`; absent at normal speed.
    pub rate: Option<f64>,
    /// Whether the source airs as it plays (an HLS or DASH manifest): the player says where it
    /// stands is live and a jump goes to the live edge rather than to a place in a recording.
    pub live: bool,
    /// The qualities it offers to pick from, best first; empty when it has no choice.
    pub qualities: Vec<String>,
    /// The quality it plays at, as one of `qualities`; empty takes the first.
    pub playing_quality: Option<String>,
    /// The caption tracks it offers, by the language code each is in: the label the menu shows.
    pub caption_tracks: BTreeMap<String, String>,
    /// The language code of the track whose words are shown; empty turns captions off.
    pub caption_language: Option<String>,
    /// The words of the chosen track, as the WebVTT document it is: drawn over the picture as
    /// the playhead reaches each cue.
    pub captions: Option<String>,
    /// Why the caption menu says so beside its name (`Captions, loading…`): the tracks are still
    /// loading, the video does not offer the chosen one, or its words could not be read. Empty
    /// while the tracks stand, and shown with no tracks at all so a video that offers none says
    /// so rather than hiding the choice.
    pub caption_notice: Option<String>,
    /// Spans of the video the view marks on its seek bar: `start|end|colour|label` for each, one
    /// after another, separated by `;` — shares `0..=1`, a colour `#rrggbb`, and a label
    /// assistive technology announces.
    #[component(data)]
    pub markers: Option<String>,
    /// Whether it begins again when it ends.
    pub repeat: bool,
    /// The audio track by its index in `audio_tracks`; absent leaves the engine's choice.
    pub audio_track: Option<i64>,
    /// The subtitle track by its index in `subtitle_tracks`; `-1` turns subtitles off.
    pub subtitle_track: Option<i64>,
    /// Play or pause was pressed: carries `true` when it plays.
    #[component(event(value = bool))]
    pub set_playing: Event,
    /// It was moved to a place in the video: carries `0..=1`.
    #[component(event(value = f64))]
    pub seek: Event,
    /// The volume was set: carries `0..=1`.
    #[component(event(value = f64))]
    pub set_volume: Event,
    /// A speed was chosen: carries it, as `1.0` is normal.
    #[component(event(value = f64))]
    pub set_rate: Event,
    /// A quality was chosen: carries its label, one of `qualities`.
    #[component(event(value = String))]
    pub select_quality: Event,
    /// A caption track was chosen: carries its language code, empty for off.
    #[component(event(value = String))]
    pub select_captions: Event,
    /// The player could not show its video: carries what the engine said, and where in the video
    /// it stopped, in seconds. A stream a source serves only partway through stops here, and the
    /// app asks the source for a fresh address and continues from that place.
    #[component(event(value = String, at = f64))]
    pub fail: Event,
    /// Where playback got to while it played, as a share of its length (`0..=1`): reported on the
    /// first frame it plays, then every five seconds, and once more when it stops, so a view
    /// remembers the place a video was left at even when nobody moved the playhead.
    #[component(event(value = f64))]
    pub progress: Event,
    /// How long it runs, in seconds, once the engine has read it.
    #[component(event(value = f64))]
    pub length: Event,
    /// The audio tracks' labels, in the order `audio_track` indexes them.
    #[component(event(value = Vec<String>))]
    pub audio_tracks: Event,
    /// The subtitle tracks' labels, in the order `subtitle_track` indexes them.
    #[component(event(value = Vec<String>))]
    pub subtitle_tracks: Event,
    /// The chapters' labels, in the order `seek` indexes them.
    #[component(event(value = Vec<String>))]
    pub chapters: Event,
    /// The chapters' start times, in seconds, in the order `chapters` names them, so a view
    /// can jump to where a chapter begins.
    #[component(event(value = Vec<f64>))]
    pub chapter_times: Event,
    /// The engine the player runs the video on, which its app builds.
    #[component(skip)]
    pub engine: Option<media::MediaEngine>,
}

/// A video player driven from a view: its picture follows what the view declares, and its
/// controls report the view's events.
/// The player's gear-menu control that asks for picture-in-picture.
pub const PICTURE_IN_PICTURE: &str = "picture_in_picture";

pub struct DeclaredVideo {
    player: VideoPlayer,
    playing: bool,
    set_playing: Event,
    set_volume: Event,
    volume_bits: u32,
    fail: Event,
    set_rate: Event,
    select_quality: Event,
    select_captions: Event,
    /// The quality labels its menu offers, by option: what `select_quality` carries.
    quality_labels: Vec<String>,
    /// The caption language codes its menu offers, by option; the first is off, an empty code.
    caption_keys: Vec<String>,
    /// The WebVTT document whose cues the player draws, so a sync that changes another prop does
    /// not read it again.
    captions_text: Option<String>,
    progress: Event,
    length: Event,
    audio_tracks: Event,
    subtitle_tracks: Event,
    chapters: Event,
    chapter_times: Event,
    /// What the player last told the view, so only a reading that moved is reported.
    reported: Reported,
    /// The address the player was opened at: a view that answers with another one for the same
    /// video (what asking the service again does) opens that one.
    source: Option<String>,
    /// The marks the view last named, so only a list that moved is applied.
    markers_text: Option<String>,
    /// The controls the view asks for now, and the ones the engine has.
    wanted: Applied,
    applied: Applied,
    /// Whether it begins again when it ends.
    repeat: bool,
    /// The jump the view asks for, and the sequence number it asked with.
    jump: Option<(f64, i64)>,
    /// Whether the person pressed Picture-in-picture since the host last asked.
    pip: std::cell::Cell<bool>,
    /// Whether the player's picture floats above the window now: where it stands follows the
    /// player, so a resize carries the surface with it.
    floating: std::cell::Cell<bool>,
    /// The sound the player decoded since the host last took it, for the host to play in every
    /// place the session's outputs name.
    audio: std::cell::RefCell<Vec<i16>>,
}

/// How far playback moves between the progress reports a view keeps: five seconds of video, so a
/// video watched without touching the playhead is remembered where it was left.
const PROGRESS_STEP_MS: u64 = 5_000;

/// How far the player's own playhead may stand from the place a view declares before it is moved
/// there: a view that declares the place it was just told is not moved back to it.
const SEEK_TOLERANCE_MS: u64 = 1_000;

/// The readings last sent to the view.
#[derive(Default)]
struct Reported {
    /// Where the view was last told playback stands, in milliseconds: a share is reported again
    /// only when a five-second step passed, or when playback stopped.
    progress_ms: Option<u64>,
    // A player waiting for its decoder knows neither the length nor the tracks.
    // Its first empty frame must not overwrite metadata saved by another view.
    duration_ms: u64,
    audio: Vec<String>,
    subtitles: Vec<String>,
    chapters: Vec<String>,
    chapter_times: Vec<f64>,
}

/// The engine controls last applied from the view's props.
#[derive(Default, Clone, Copy)]
struct Applied {
    rate: Option<f64>,
    audio: Option<i64>,
    subtitles: Option<i64>,
    seek_to_seq: Option<i64>,
}

fn bind_seek(player: &mut VideoPlayer, seek: Event) {
    player.on_seek = if seek.is_none() {
        None
    } else {
        Some(Box::new(move |share| seek.fire(Some(Value::Float(share)))))
    };
}

impl DeclaredVideo {
    /// The player the props describe.
    #[must_use]
    pub fn new(props: VideoPlayerProps) -> Self {
        let VideoPlayerProps {
            title,
            poster,
            playing,
            position,
            duration,
            seek_to,
            seek_to_seq,
            source,
            volume,
            muted,
            rate,
            live,
            qualities,
            playing_quality,
            caption_tracks,
            caption_language,
            captions,
            caption_notice,
            markers,
            repeat,
            audio_track,
            subtitle_track,
            set_playing,
            seek,
            set_volume,
            set_rate,
            select_quality,
            select_captions,
            fail,
            progress,
            length,
            audio_tracks,
            subtitle_tracks,
            chapters,
            chapter_times,
            engine,
        } = props;
        let mut player = VideoPlayer::new();
        player.set_live(live);
        if let Some(rate) = rate {
            player.set_rate(tilo_ui_base::num::f32_of_f64(rate));
        }
        if let Some(vtt) = captions.as_deref() {
            player.set_captions(Some(vtt));
        }
        player.set_markers(markers.as_deref());
        if let Some(engine) = engine {
            player.set_engine(engine);
        }
        // The player's own controls are the shared ones; picture-in-picture is one of them,
        // offered to every view that draws a player, so an app never builds one itself.
        player.set_setting(PlayerSetting::button(
            PICTURE_IN_PICTURE,
            tilo_ui_base::icons::Icon::PictureInPicture2,
            tilo_ui_base::i18n::widget_format("media-picture-in-picture", &[]),
            0,
        ));
        if let Some(address) = &source {
            // A window that draws a declared player is the one that plays its video: the
            // toolkit builds the engine there, over whatever decoder the process carries. The
            // address is the one the host handed over, already a medium this process plays.
            // The sound is captured rather than played on a device: the session's `outputs`
            // name every place it comes out, and the host routes the one stream there.
            if tilo_ui::NATIVE {
                player.ensure_engine(|| {
                    media::MediaEngine::with_config(media::EngineConfig::default().captured())
                });
            }
            player.open(Source::for_uri(address));
        }
        if let Some(duration) = duration {
            player.set_duration_ms(seconds_to_ms(duration));
        }
        if let Some(title) = title {
            player.set_now_playing(NowPlaying {
                title,
                ..NowPlaying::default()
            });
        }
        if let Some(poster) = poster {
            let store = tilo_ui::pictures::Pictures::window().store().clone();
            player.set_poster(Some(tilo_ui::widget::MediaSource::Url {
                store,
                url: poster,
            }));
        }
        if let Some(volume) = volume
            && (!muted || volume > 0.0)
        {
            player.set_volume(tilo_ui_base::num::f32_of_f64(volume));
        }
        if muted {
            player.toggle_mute();
        }
        if playing {
            player.play();
        }
        // A live stream has no place to resume from: it starts at its edge, and `seek_to_ms`
        // would send it there anyway.
        if let Some(position) = position
            && !live
        {
            player.seek_to_ms(seconds_to_ms(position));
        }
        bind_seek(&mut player, seek);
        let mut video = Self {
            volume_bits: player.effective_volume().to_bits(),
            set_volume,
            player,
            playing,
            set_playing,
            fail,
            set_rate,
            select_quality,
            select_captions,
            quality_labels: Vec::new(),
            caption_keys: Vec::new(),
            captions_text: captions,
            markers_text: markers,
            progress,
            length,
            audio_tracks,
            subtitle_tracks,
            chapters,
            chapter_times,
            reported: Reported::default(),
            applied: Applied::default(),
            wanted: Applied {
                rate,
                audio: audio_track,
                subtitles: subtitle_track,
                seek_to_seq: None,
            },
            jump: seek_to.zip(seek_to_seq),
            repeat,
            source,
            pip: std::cell::Cell::new(false),
            floating: std::cell::Cell::new(false),
            audio: std::cell::RefCell::new(Vec::new()),
        };
        video.refresh_settings(
            rate.unwrap_or(f64::from(video.player.rate())),
            &qualities,
            playing_quality.as_deref(),
            &caption_tracks,
            caption_language.as_deref(),
            caption_notice.as_deref(),
        );
        video
    }

    /// Offer the speed, quality and caption choices in the settings menu, with what is chosen
    /// now, and keep by option what choosing one reports.
    fn refresh_settings(
        &mut self,
        rate: f64,
        qualities: &[String],
        playing_quality: Option<&str>,
        caption_tracks: &BTreeMap<String, String>,
        caption_language: Option<&str>,
        caption_notice: Option<&str>,
    ) {
        let selected_rate = PLAYBACK_RATES
            .iter()
            .position(|candidate| (*candidate - rate).abs() < f64::EPSILON)
            .unwrap_or(3);
        self.player.set_setting(PlayerSetting::choice(
            "playback-rate",
            tilo_ui_base::icons::Icon::Gauge,
            tilo_ui_base::i18n::widget_format("media-playback-speed", &[]),
            0,
            PLAYBACK_RATES
                .iter()
                .map(|rate| format!("{rate}×"))
                .collect(),
            selected_rate,
        ));

        if qualities.is_empty() {
            self.player.remove_setting("quality");
            self.quality_labels.clear();
        } else {
            let selected = playing_quality
                .and_then(|chosen| qualities.iter().position(|label| label == chosen))
                .unwrap_or(0);
            self.player.set_setting(PlayerSetting::choice(
                "quality",
                tilo_ui_base::icons::Icon::Monitor,
                tilo_ui_base::i18n::widget_format("media-quality", &[]),
                0,
                qualities.to_vec(),
                selected,
            ));
            self.quality_labels = qualities.to_vec();
        }

        if caption_tracks.is_empty() && caption_notice.is_none() {
            self.player.remove_setting("captions");
            self.caption_keys.clear();
        } else {
            let mut options = vec![tilo_ui_base::i18n::widget_format("media-captions-off", &[])];
            let mut keys = vec![String::new()];
            for (language, label) in caption_tracks {
                options.push(label.clone());
                keys.push(language.clone());
            }
            let selected = caption_language
                .and_then(|chosen| keys.iter().position(|key| key == chosen))
                .unwrap_or(0);
            // A view whose player offers captions says why they are not there below the name:
            // that they load, are not offered, or could not be read. An empty reason is the
            // plain name, which a video that offers none still shows with Off.
            let name = match caption_notice {
                Some(why) if !why.is_empty() => tilo_ui_base::i18n::widget_format(
                    "media-captions-named",
                    &[("why", why.into())],
                ),
                _ => tilo_ui_base::i18n::widget_format("media-captions", &[]),
            };
            self.player.set_setting(PlayerSetting::choice(
                "captions",
                tilo_ui_base::icons::Icon::Captions,
                name,
                0,
                options,
                selected,
            ));
            self.caption_keys = keys;
        }
    }

    /// The player, for a host to lay out.
    #[must_use]
    pub fn player(&mut self) -> &mut VideoPlayer {
        &mut self.player
    }

    /// Report what the player offers the view since the last frame: the play state it moved to,
    /// where it stands, how long it runs, its tracks and chapters. Also apply the controls that
    /// changed, and begin again when the view asked it to repeat. The app's player stays the one
    /// truth.
    fn report(&mut self) {
        // A control the person pressed in the player's own gear menu: picture-in-picture is one
        // the host answers, so the player keeps it for the walk that takes it.
        for event in self.player.take_setting_events() {
            match event {
                PlayerSettingEvent::Activated { id } if id == PICTURE_IN_PICTURE => {
                    self.pip.set(true);
                }
                PlayerSettingEvent::Chose { id, index } if id == "playback-rate" => {
                    if let Some(rate) = PLAYBACK_RATES.get(index) {
                        self.set_rate.fire(Some(Value::Float(*rate)));
                    }
                }
                PlayerSettingEvent::Chose { id, index } if id == "quality" => {
                    if let Some(label) = self.quality_labels.get(index) {
                        self.select_quality.fire(Some(Value::Text(label.clone())));
                    }
                }
                PlayerSettingEvent::Chose { id, index } if id == "captions" => {
                    let key = self.caption_keys.get(index).cloned().unwrap_or_default();
                    self.select_captions.fire(Some(Value::Text(key)));
                }
                _ => {}
            }
        }
        // What the engine said, or the decoder or the limit it hit: a view shows it as the
        // player's failure instead of a picture that never came.
        for event in self.player.take_media_events() {
            if let Some(reason) = failure_of(&event) {
                let position = tilo_ui_base::num::f64_of_u64(self.player.position_ms()) / 1000.0;
                self.fail.fire(Some(Value::List(vec![
                    Value::Text(reason),
                    Value::Float(position),
                ])));
            }
        }
        let volume = self.player.effective_volume();
        if self.volume_bits != volume.to_bits() {
            self.volume_bits = volume.to_bits();
            self.set_volume.fire(Some(Value::Float(f64::from(volume))));
        }
        let playing = self.player.is_playing();
        if playing != self.playing {
            self.playing = playing;
            self.set_playing.fire(Some(Value::Bool(playing)));
        }
        let duration_ms = self.player.duration_ms();
        if self.player.duration_known && self.reported.duration_ms != duration_ms {
            self.reported.duration_ms = duration_ms;
            self.length.fire(Some(Value::Float(
                tilo_ui_base::num::f64_of_u64(duration_ms) / 1000.0,
            )));
        }
        // After the length went to the view, so the share it reads names a place in a video it
        // knows the length of.
        if self.player.duration_known {
            self.report_progress(playing);
        }
        let audio: Vec<String> = self
            .player
            .engine()
            .map(|engine| {
                engine
                    .audio_tracks()
                    .into_iter()
                    .map(|track| track.label)
                    .collect()
            })
            .unwrap_or_default();
        if self.reported.audio != audio {
            self.reported.audio.clone_from(&audio);
            self.audio_tracks.fire(Some(labels(audio)));
        }
        let subtitles: Vec<String> = self
            .player
            .engine()
            .map(|engine| {
                engine
                    .subtitle_tracks()
                    .into_iter()
                    .map(|track| track.label)
                    .collect()
            })
            .unwrap_or_default();
        if self.reported.subtitles != subtitles {
            self.reported.subtitles.clone_from(&subtitles);
            self.subtitle_tracks.fire(Some(labels(subtitles)));
        }
        let (chapters, chapter_times) = self
            .player
            .engine()
            .map(|engine| chapters_and_times(engine.chapters()))
            .unwrap_or_default();
        self.report_chapters(chapters, chapter_times);
        if let Some((seconds, seq)) = self.jump
            && self.applied.seek_to_seq != Some(seq)
        {
            self.player.seek_to_ms(seconds_to_ms(seconds));
            self.applied.seek_to_seq = Some(seq);
        }
        if let Some(engine) = self.player.engine_mut() {
            if self.wanted.rate != self.applied.rate {
                if let Some(rate) = self.wanted.rate {
                    engine.set_rate(tilo_ui_base::num::f32_of_f64(rate));
                }
                self.applied.rate = self.wanted.rate;
            }
            if self.wanted.audio != self.applied.audio {
                if let Some(index) = self
                    .wanted
                    .audio
                    .and_then(|index| u32::try_from(index).ok())
                {
                    engine.select_audio_track(index);
                }
                self.applied.audio = self.wanted.audio;
            }
            if self.wanted.subtitles != self.applied.subtitles {
                engine.select_subtitle_track(
                    self.wanted
                        .subtitles
                        .and_then(|index| u32::try_from(index).ok()),
                );
                self.applied.subtitles = self.wanted.subtitles;
            }
            // The sound belongs to the host: it plays it wherever the session's outputs name.
            let samples = engine.take_audio();
            if !samples.is_empty() {
                self.audio.borrow_mut().extend(samples);
            }
        }
        if self.repeat
            && self.player.is_playing()
            && self.player.duration_known
            && duration_ms > 0
            && self.player.position_ms().saturating_add(250) >= duration_ms
        {
            self.player.seek_to_ms(0);
        }
    }
}

impl DeclaredVideo {
    fn report_chapters(&mut self, chapters: Vec<String>, chapter_times: Vec<f64>) {
        if self.reported.chapters != chapters {
            self.reported.chapters.clone_from(&chapters);
            self.chapters.fire(Some(labels(chapters)));
        }
        if self.reported.chapter_times != chapter_times {
            self.reported.chapter_times.clone_from(&chapter_times);
            self.chapter_times.fire(Some(Value::List(
                chapter_times.into_iter().map(Value::Float).collect(),
            )));
        }
    }

    /// Report where playback got to, as the share of the video's length the view keeps: once on
    /// the first frame it plays, then every five-second step, and once when it stops or ends. A
    /// player that has not started is not reported at zero, which reads as a video watched whole.
    fn report_progress(&mut self, playing: bool) {
        let position = self.player.position_ms();
        if position == 0 {
            return;
        }
        let due = if playing {
            self.reported
                .progress_ms
                .is_none_or(|was| position / PROGRESS_STEP_MS != was / PROGRESS_STEP_MS)
        } else {
            self.reported.progress_ms != Some(position)
        };
        if !due {
            return;
        }
        let duration = self.player.duration_ms();
        if duration == 0 {
            return;
        }
        self.reported.progress_ms = Some(position);
        let share =
            tilo_ui_base::num::f64_of_u64(position) / tilo_ui_base::num::f64_of_u64(duration);
        self.progress
            .fire(Some(Value::Float(share.clamp(0.0, 1.0))));
    }
}

/// Why the player could not go on, in the words the view shows it by: `None` for an event that is
/// not a failure.
fn failure_of(event: &media::MediaEvent) -> Option<String> {
    match event {
        media::MediaEvent::Error(reason) => Some(reason.clone()),
        media::MediaEvent::MissingDecoder { codec } => Some(tilo_ui_base::i18n::widget_format(
            "media-missing-decoder",
            &[("codec", codec.as_str().into())],
        )),
        media::MediaEvent::LimitReached => Some(tilo_ui_base::i18n::widget_format(
            "media-playback-limit",
            &[],
        )),
        _ => None,
    }
}

/// `seconds` as whole milliseconds, clamped at zero.
fn seconds_to_ms(seconds: f64) -> u64 {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a position in whole milliseconds, clamped at zero"
    )]
    let ms = (seconds.max(0.0) * 1000.0) as u64;
    ms
}

/// The labels as the view reads them, as a list of text.
fn labels(labels: Vec<String>) -> Value {
    Value::List(labels.into_iter().map(Value::Text).collect())
}

impl PictureInPictureProvider for DeclaredVideo {
    fn wants_picture_in_picture(&self) -> bool {
        self.pip.get()
    }

    /// The floating picture the person asked for: the player's own region, the picture's shape,
    /// and the video's title. Taken once, so one press makes one surface.
    fn take_picture_in_picture(&self) -> Option<PictureInPictureAsk> {
        if !self.pip.replace(false) {
            return None;
        }
        let region = tilo_ui_base::widget::Widget::get_rect(&self.player);
        if region.width() < 1.0 || region.height() < 1.0 {
            return None;
        }
        let aspect = (region.width() / region.height()).clamp(0.4, 2.8);
        self.floating.set(true);
        Some(PictureInPictureAsk {
            region,
            aspect,
            title: self.player.now_playing().title.clone(),
        })
    }

    fn picture_in_picture_floating(&self) -> bool {
        self.floating.get()
    }

    /// The shell's picture went away: the player draws in its own window again, and no surface
    /// of it is coming back on its own.
    fn picture_in_picture_returned(&mut self) {
        self.floating.set(false);
    }

    /// Where the player stands now: a window that resized carries its picture with it.
    fn floating_picture_in_picture_region(&self) -> Option<vello::kurbo::Rect> {
        if !self.floating.get() {
            return None;
        }
        let region = tilo_ui_base::widget::Widget::get_rect(&self.player);
        (region.width() >= 1.0 && region.height() >= 1.0).then_some(region)
    }

    /// The player's picture and controls, drawn over the floating window's own overlay at the
    /// place the shell stands it.
    fn draw_picture_in_picture(
        &mut self,
        source: vello::kurbo::Rect,
        target: vello::kurbo::Rect,
        ctx: &mut tilo_ui_base::draw::DrawCtx<'_>,
    ) -> bool {
        if source.width() < 1.0
            || source.height() < 1.0
            || target.width() < 1.0
            || target.height() < 1.0
        {
            return false;
        }
        #[allow(
            unused_variables,
            unused_mut,
            reason = "a draw binds only the parts it uses"
        )]
        let (scene, transform, text, theme, env) = ctx.parts();
        let onto = vello::kurbo::Affine::translate(target.origin().to_vec2())
            .pre_scale_non_uniform(
                target.width() / source.width(),
                target.height() / source.height(),
            )
            .pre_translate(-source.origin().to_vec2());
        tilo_ui_base::widget::draw_child(
            &mut self.player,
            scene,
            transform * onto,
            text,
            theme,
            &env,
        );
        true
    }
}

impl tilo_ui_base::widget::AudioTapProvider for DeclaredVideo {
    /// The sound the player decoded since the host last asked, for the host to play in every
    /// place the session's outputs name. One pipeline decodes it; the host fans it out.
    fn take_audio(&self) -> Vec<i16> {
        std::mem::take(&mut *self.audio.borrow_mut())
    }
}

impl tilo_ui_base::widget::Widget for DeclaredVideo {
    // A view's player offers picture-in-picture, and its sound to the host; the host walks the
    // tree it draws to find it.
    tilo_ui_base::provides!(
        dyn PictureInPictureProvider,
        dyn tilo_ui_base::widget::AudioTapProvider
    );

    fn needs_redraw(&self) -> bool {
        self.player.needs_redraw() || self.player.needs_animation_frame()
    }

    fn mark_drawn(&mut self) {
        self.player.mark_drawn();
    }

    fn needs_animation_frame(&self) -> bool {
        self.player.needs_animation_frame()
    }

    /// The player is the leaf this view draws, so the motion setting and the frames it waits for
    /// are the player's: a host walking the tree reaches them here.
    fn set_motion_reduced(&mut self, reduced: bool) {
        self.player.set_motion_reduced(reduced);
    }

    /// The next picture of what plays, and the fade of its controls.
    fn next_wake_deadline(&self) -> Option<tilo_clock::time::Instant> {
        self.player.next_wake_deadline()
    }

    fn serve_deadline(&mut self, now: tilo_clock::time::Instant) -> bool {
        self.player.serve_deadline(now)
    }

    fn is_layout_dirty(&self) -> bool {
        tilo_ui_base::widget::Widget::is_layout_dirty(&self.player)
    }

    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn as_any_mut(&mut self) -> Option<&mut dyn std::any::Any> {
        Some(self)
    }

    fn sync(
        &mut self,
        state: &tilo_ui_base::widget::AppModel,
        path: &tilo_ui_base::widget::ModelPath,
    ) {
        self.player.sync(state, path);
        self.report();
    }

    fn update(
        &mut self,
        state: &tilo_ui_base::widget::AppModel,
        path: &tilo_ui_base::widget::ModelPath,
    ) -> bool {
        let changed = self.player.update(state, path);
        self.report();
        changed
    }

    fn build_layout(
        &mut self,
        taffy: &mut taffy::TaffyTree<()>,
        theme: &tilo_ui_base::theme::Theme,
        node_map: &mut std::collections::HashMap<
            taffy::NodeId,
            *mut dyn tilo_ui_base::widget::Widget,
        >,
    ) -> taffy::NodeId {
        // The player's own leaf, measured as the player is: a view's player is the leaf the
        // layout asks for its size, so a column that grows with what it holds grows to hold it.
        let node = self.player.build_layout(taffy, theme, node_map);
        node_map.insert(
            node,
            std::ptr::from_mut::<dyn tilo_ui_base::widget::Widget>(self),
        );
        node
    }

    fn measure(
        &mut self,
        known: taffy::Size<Option<f32>>,
        available: taffy::Size<taffy::AvailableSpace>,
        text_renderer: &mut tilo_ui_base::text_render::TextRenderer,
    ) -> taffy::Size<f32> {
        tilo_ui_base::widget::Widget::measure(&mut self.player, known, available, text_renderer)
    }

    fn apply_layout(
        &mut self,
        taffy: &taffy::TaffyTree<()>,
        node: taffy::NodeId,
        origin: vello::kurbo::Point,
    ) {
        self.player.apply_layout(taffy, node, origin);
    }

    fn draw(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        #[allow(
            unused_variables,
            unused_mut,
            reason = "a draw binds only the parts it uses"
        )]
        let (scene, transform, text, theme, mut env) = ctx.parts();
        self.player.draw_child(scene, transform, text, theme, &env);
    }

    fn handle_event(
        &mut self,
        event: &winit::event::WindowEvent,
        ctx: &mut tilo_ui_base::widget::EventCtx<'_>,
    ) {
        self.player.handle_event(event, ctx);
    }

    fn get_rect(&self) -> vello::kurbo::Rect {
        self.player.get_rect()
    }

    fn name(&self) -> &'static str {
        "VideoPlayer"
    }

    fn accessibility(&self) -> Option<tilo_ui_base::a11y::AccessNode> {
        self.player.accessibility()
    }
}

impl Described for DeclaredVideo {
    type Props = VideoPlayerProps;

    fn from_props(_key: &str, props: VideoPlayerProps) -> Self {
        Self::new(props)
    }

    /// A changed play state, position or control takes in place.
    fn set_props(&mut self, props: VideoPlayerProps) -> bool {
        let VideoPlayerProps {
            playing,
            position,
            duration,
            seek_to,
            seek_to_seq,
            source,
            volume,
            rate,
            qualities,
            playing_quality,
            caption_tracks,
            caption_language,
            captions,
            caption_notice,
            markers,
            repeat,
            audio_track,
            subtitle_track,
            muted,
            set_playing,
            set_volume,
            seek,
            fail,
            set_rate,
            select_quality,
            select_captions,
            progress,
            length,
            audio_tracks,
            subtitle_tracks,
            chapters,
            chapter_times,
            ..
        } = props;
        self.fail = fail;
        self.set_playing = set_playing;
        self.set_volume = set_volume;
        bind_seek(&mut self.player, seek);
        self.set_rate = set_rate;
        self.select_quality = select_quality;
        self.select_captions = select_captions;
        self.progress = progress;
        self.length = length;
        self.audio_tracks = audio_tracks;
        self.subtitle_tracks = subtitle_tracks;
        self.chapters = chapters;
        self.chapter_times = chapter_times;
        self.repeat = repeat;
        self.wanted = Applied {
            rate,
            audio: audio_track,
            subtitles: subtitle_track,
            seek_to_seq: self.wanted.seek_to_seq,
        };
        self.jump = seek_to.zip(seek_to_seq);
        self.playing = playing;
        if playing {
            self.player.play();
        } else {
            self.player.pause();
        }
        // A view can echo mute as zero. Keep the level to restore on unmute.
        if let Some(volume) = volume
            && (!muted || volume > 0.0)
        {
            let level = tilo_ui_base::num::f32_of_f64(volume);
            if level.to_bits() != self.player.volume().to_bits() {
                self.player.set_volume(level);
            }
        }
        if self.player.muted != muted {
            self.player.toggle_mute();
        }
        self.volume_bits = self.player.effective_volume().to_bits();
        if let Some(rate) = rate {
            self.player.set_rate(tilo_ui_base::num::f32_of_f64(rate));
        }
        if captions.as_deref() != self.captions_text.as_deref() {
            self.player.set_captions(captions.as_deref());
            self.captions_text = captions;
        }
        if markers.as_deref() != self.markers_text.as_deref() {
            self.player.set_markers(markers.as_deref());
            self.markers_text = markers;
        }
        if source == self.source {
            if let Some(duration) = duration {
                self.player.set_duration_ms(seconds_to_ms(duration));
            }
            if let Some(position) = position {
                // A view that declares the place it was just told is not moved back to it.
                let at = seconds_to_ms(position);
                let standing = self.player.position_ms();
                if at.abs_diff(standing) > SEEK_TOLERANCE_MS {
                    self.player.seek_to_ms(at);
                }
            }
        } else {
            // Another quality of the same video opens where the playhead is; a first source opens
            // at the place the view says the person left off. A view that answers with another
            // address after a failure plays what it now names.
            let at = self.source.is_some().then(|| self.player.position_ms());
            if let Some(address) = source.as_deref() {
                if tilo_ui::NATIVE {
                    self.player.ensure_engine(|| {
                        media::MediaEngine::with_config(media::EngineConfig::default().captured())
                    });
                }
                self.player.open(Source::for_uri(address));
                if let Some(duration) = duration {
                    self.player.set_duration_ms(seconds_to_ms(duration));
                }
                if self.playing {
                    self.player.play();
                }
                if let Some(at) = at {
                    self.player.seek_to_ms(at);
                } else if let Some(position) = position {
                    self.player.seek_to_ms(seconds_to_ms(position));
                }
            }
            self.source = source;
            self.reported = Reported::default();
            self.applied = Applied::default();
        }
        self.refresh_settings(
            rate.unwrap_or(f64::from(self.player.rate())),
            &qualities,
            playing_quality.as_deref(),
            &caption_tracks,
            caption_language.as_deref(),
            caption_notice.as_deref(),
        );
        true
    }
}

/// A video's chapters as a view reads them: their labels, and where each begins in seconds.
fn chapters_and_times(chapters: Vec<media::MediaChapter>) -> (Vec<String>, Vec<f64>) {
    let labels = chapters
        .iter()
        .map(|chapter| chapter.label.clone())
        .collect();
    let times = chapters
        .iter()
        .map(|chapter| chapter.start_ms as f64 / 1000.0)
        .collect();
    (labels, times)
}

/// The state the view used to declare, kept so a host that plays on its own reports each change.
#[allow(dead_code, reason = "a host reports every change of this state")]
fn _playing(_: PlaybackState) {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PlayerSettingControl;

    #[test]
    fn waiting_for_the_first_frame_preserves_saved_metadata() {
        use tilo_ui_base::component::Intent;
        let queue = tilo_ui_base::Intents::default();
        let listen = |name| Event::View(Intent::new(&queue, "clip", name));
        let mut video = DeclaredVideo::new(VideoPlayerProps {
            length: listen("length"),
            audio_tracks: listen("audio"),
            subtitle_tracks: listen("subtitles"),
            chapters: listen("chapters"),
            chapter_times: listen("times"),
            ..VideoPlayerProps::default()
        });
        video.report();
        assert!(queue.take().is_empty());
        video.player.set_duration_ms(60_000);
        video.report();
        assert_eq!(queue.take()[0].value, Some(Value::Float(60.0)));
        video.report();
        assert!(queue.take().is_empty());
    }

    #[test]
    fn controls_follow_the_new_binding_and_unmute_restores_the_level() {
        use tilo_ui_base::component::Intent;
        let queue = tilo_ui_base::Intents::default();
        let props = |key, muted| VideoPlayerProps {
            volume: Some(if muted { 0.0 } else { 0.5 }),
            muted,
            seek: Event::View(Intent::new(&queue, key, "seek")),
            set_volume: Event::View(Intent::new(&queue, key, "volume")),
            set_playing: Event::View(Intent::new(&queue, key, "play")),
            chapter_times: Event::View(Intent::new(&queue, key, "times")),
            ..VideoPlayerProps::default()
        };
        let mut video = DeclaredVideo::new(props("first", false));
        video.set_props(props("second", false));
        video.player.set_duration_ms(10000);
        video.player.seek_to_ms(5000);
        video.player.toggle_mute();
        video.player.play();
        video.report();
        video.report_chapters(vec!["Pier".into()], vec![0.0]);
        let events = queue.take();
        assert!(events.iter().all(|event| event.key == "second"));
        for name in ["seek", "volume", "play", "times"] {
            assert!(events.iter().any(|event| event.event == name), "{events:?}");
        }
        video.set_props(props("second", true));
        video.report_chapters(Vec::new(), Vec::new());
        assert_eq!(queue.take()[0].value, Some(Value::List(Vec::new())));
        video.report();
        assert!(queue.take().is_empty());
        video.player.toggle_mute();
        video.report();
        assert_eq!(queue.take()[0].value, Some(Value::Float(0.5)));
    }

    /// Every view's player offers picture-in-picture as one of its own controls, so an app never
    /// builds the control itself.
    #[test]
    fn a_declared_player_offers_picture_in_picture() {
        let video = DeclaredVideo::new(VideoPlayerProps::default());
        let setting = video
            .player
            .settings()
            .iter()
            .find(|setting| setting.id == PICTURE_IN_PICTURE)
            .expect("the player offers picture-in-picture");
        assert!(
            matches!(setting.control, PlayerSettingControl::Button),
            "it is a control that runs when pressed: {:?}",
            setting.control
        );
    }

    /// A chapter's label and the place it begins travel together, so a view jumps to where the
    /// chapter starts rather than guessing one.
    #[test]
    fn chapters_carry_where_each_begins() {
        let (labels, times) = chapters_and_times(vec![
            media::MediaChapter {
                id: "opening".into(),
                label: "Opening".into(),
                start_ms: 0,
            },
            media::MediaChapter {
                id: "market".into(),
                label: "The market".into(),
                start_ms: 8_500,
            },
        ]);
        assert_eq!(labels, ["Opening", "The market"]);
        assert_eq!(times, [0.0, 8.5], "each chapter's start, in seconds");
    }

    /// A person's reduced-motion setting reaches the player the view draws: the host walking the
    /// tree hands it to the view, and the view draws no leaf but the player.
    #[test]
    fn a_views_player_hears_the_persons_reduced_motion() {
        use tilo_ui_base::widget::Widget as _;
        let mut video = DeclaredVideo::new(VideoPlayerProps::default());
        video.player.rect = vello::kurbo::Rect::new(0.0, 0.0, 640.0, 360.0);
        video.player.show_controls();
        // A frame drew them, so what stands is what its opacity fades.
        video.player.reveal_unpainted = false;
        let until = video
            .player
            .controls_visible_until
            .expect("the show names when they go");
        let fading = tilo_ui_base::motion::Transient::exit_starts(
            tilo_ui_base::motion::Transient::CONFIRMATION,
            until,
            tilo_ui_base::tokens::EffectiveMotion::default(),
        );
        assert!(fading < until, "the controls fade before they go");
        let into_the_fade = until
            .checked_sub(tilo_clock::time::Duration::from_millis(5))
            .expect("the last moments of the fade");
        tilo_clock::time::testing::with_monotonic_time(into_the_fade, || {
            assert!(
                video.player.controls_opacity() < 0.9,
                "mid-fade, the controls are mostly gone"
            );
            assert!(video.needs_animation_frame(), "the fade moves them");
            video.set_motion_reduced(true);
            assert_eq!(
                video.player.controls_opacity(),
                1.0,
                "reduced motion shows them whole, with no fade to animate"
            );
            assert!(
                !video.needs_animation_frame(),
                "and asks for no frames to fade them"
            );
        });
    }
}
