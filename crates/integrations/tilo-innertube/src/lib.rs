//! The `YouTube` queries Music and Tube make, each compiled once.
//!
//! rustypipe's queries are generic and async, so an app that awaits one instantiates
//! the query's whole request and response path in its own binary: about 800 KB of
//! code in each of Music and Tube. Each function here fixes one query's types and
//! returns a boxed future, so that code is compiled in this crate instead.
//!
//! They are `#[inline(never)]`: inlined into the app, a call would instantiate the
//! query there again.

use std::future::Future;
use std::pin::Pin;

use rustypipe::client::{ClientType, RustyPipeQuery};
use rustypipe::error::Error;
use rustypipe::model::paginator::Paginator;
use rustypipe::model::{
    AlbumItem, Channel, Comment, MusicAlbum, MusicArtist, MusicCharts, MusicItem, MusicPlaylist,
    MusicSearchResult, MusicSearchSuggestion, Playlist, SearchResult, TrackItem, VideoDetails,
    VideoItem, VideoPlayer, VideoStream, YouTubeItem,
};
use rustypipe::param::Country;
use rustypipe::param::search_filter::SearchFilter;

/// The instant type rustypipe sends a video's publish date as, re-exported so a
/// crate reading one through this crate's models need not depend on `time`.
pub use time;

pub type Query<'a, T> = Pin<Box<dyn Future<Output = Result<T, Error>> + 'a>>;

#[must_use]
#[inline(never)]
pub fn music_search_tracks<'a>(
    q: &'a RustyPipeQuery,
    query: &'a str,
) -> Query<'a, MusicSearchResult<TrackItem>> {
    Box::pin(q.music_search_tracks(query))
}

#[must_use]
#[inline(never)]
pub fn music_search_main<'a>(
    q: &'a RustyPipeQuery,
    query: &'a str,
) -> Query<'a, MusicSearchResult<MusicItem>> {
    Box::pin(q.music_search_main(query))
}

#[must_use]
#[inline(never)]
pub fn music_search_suggestion<'a>(
    q: &'a RustyPipeQuery,
    query: &'a str,
) -> Query<'a, MusicSearchSuggestion> {
    Box::pin(q.music_search_suggestion(query))
}

/// The client the player is asked as. Its stream URLs need neither the player
/// script (whose signature code rustypipe's deobfuscator has to keep up with)
/// nor a `PoToken`, and they serve every byte range of the whole file, so a
/// plain HTTP source can stream, seek and reach the end. The iOS, TV and
/// Android VR clients' URLs are refused past the first segment without a
/// `PoToken`.
pub const PLAYER_CLIENT: ClientType = ClientType::Android;

/// A video's player response: its streams, their URLs and its captions, asked
/// as [`PLAYER_CLIENT`].
#[must_use]
#[inline(never)]
pub fn player<'a>(q: &'a RustyPipeQuery, video_id: &'a str) -> Query<'a, VideoPlayer> {
    Box::pin(q.player_from_client(video_id, PLAYER_CLIENT))
}

#[must_use]
#[inline(never)]
pub fn music_charts(q: &RustyPipeQuery, country: Option<Country>) -> Query<'_, MusicCharts> {
    Box::pin(q.music_charts(country))
}

#[must_use]
#[inline(never)]
pub fn music_new_albums(q: &RustyPipeQuery) -> Query<'_, Vec<AlbumItem>> {
    Box::pin(q.music_new_albums())
}

/// An artist's page; with `all_albums`, every album and not the first few.
#[must_use]
#[inline(never)]
pub fn music_artist<'a>(
    q: &'a RustyPipeQuery,
    artist_id: &'a str,
    all_albums: bool,
) -> Query<'a, MusicArtist> {
    Box::pin(q.music_artist(artist_id, all_albums))
}

#[must_use]
#[inline(never)]
pub fn music_album<'a>(q: &'a RustyPipeQuery, album_id: &'a str) -> Query<'a, MusicAlbum> {
    Box::pin(q.music_album(album_id))
}

#[must_use]
#[inline(never)]
pub fn music_playlist<'a>(q: &'a RustyPipeQuery, playlist_id: &'a str) -> Query<'a, MusicPlaylist> {
    Box::pin(q.music_playlist(playlist_id))
}

#[must_use]
#[inline(never)]
pub fn search<'a>(q: &'a RustyPipeQuery, query: &'a str) -> Query<'a, SearchResult<YouTubeItem>> {
    Box::pin(q.search::<YouTubeItem, _>(query))
}

#[must_use]
#[inline(never)]
pub fn search_filter<'a>(
    q: &'a RustyPipeQuery,
    query: &'a str,
    filter: &'a SearchFilter,
) -> Query<'a, SearchResult<YouTubeItem>> {
    Box::pin(q.search_filter::<YouTubeItem, _>(query, filter))
}

#[must_use]
#[inline(never)]
pub fn playlist<'a>(q: &'a RustyPipeQuery, playlist_id: &'a str) -> Query<'a, Playlist> {
    Box::pin(q.playlist(playlist_id))
}

/// A video's details: its title, channel, description, the videos recommended
/// beside it and the first page of its comments.
#[must_use]
#[inline(never)]
pub fn video_details<'a>(q: &'a RustyPipeQuery, video_id: &'a str) -> Query<'a, VideoDetails> {
    Box::pin(q.video_details(video_id))
}

#[must_use]
#[inline(never)]
pub fn channel_videos<'a>(
    q: &'a RustyPipeQuery,
    channel_id: &'a str,
) -> Query<'a, Channel<Paginator<VideoItem>>> {
    Box::pin(q.channel_videos(channel_id))
}

#[must_use]
#[inline(never)]
pub fn trending(q: &RustyPipeQuery) -> Query<'_, Vec<VideoItem>> {
    Box::pin(q.trending())
}

#[must_use]
#[inline(never)]
pub fn next_comments<'a>(
    page: &'a Paginator<Comment>,
    q: &'a RustyPipeQuery,
) -> Query<'a, Option<Paginator<Comment>>> {
    Box::pin(page.next(q))
}

/// The streams that play as one file, best first: picture and sound together, no DRM.
///
/// Only progressive streams serve every byte range of the file without a
/// `PoToken`; adaptive audio-only and video-only streams are refused past
/// their first segment, so a player handed one stops after a few seconds.
pub fn playable_streams(streams: &[VideoStream]) -> Vec<&VideoStream> {
    let mut playable: Vec<&VideoStream> = streams
        .iter()
        .filter(|stream| stream.drm_systems.is_empty())
        .collect();
    playable.sort_by_key(|stream| std::cmp::Reverse((stream.height, stream.bitrate)));
    playable
}

/// The stream to play among a player answer's `video_streams`: one URL
/// carrying picture and sound together, no taller than `max_height` when one
/// is (`None` takes the tallest).
///
/// Music plays the sound of the smallest one. DRM streams are never picked.
#[must_use]
pub fn whole_file_stream(streams: &[VideoStream], max_height: Option<u32>) -> Option<&VideoStream> {
    let playable = playable_streams(streams);
    match max_height {
        None => playable.first().copied(),
        Some(cap) => playable
            .iter()
            .find(|stream| stream.height <= cap)
            .or_else(|| playable.last())
            .copied(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn player_script_preserves_unicode_and_reports_exceptions() {
        let runtime = rquickjs::Runtime::new().expect("QuickJS runtime");
        let context = rquickjs::Context::full(&runtime).expect("JavaScript context");
        context.with(|ctx| {
            let transform: rquickjs::Function = ctx
                .eval(
                    "(s) => {
                        if (!s) throw new Error('empty input');
                        return Array.from(s).reverse().join('');
                    }",
                )
                .expect("compile a player function");
            let result: String = transform.call(("a🎵bc",)).expect("transform text");
            assert_eq!(result, "cb🎵a");
            assert!(matches!(
                transform.call::<_, String>(("",)),
                Err(rquickjs::Error::Exception)
            ));
            assert!(ctx.catch().is_error());
        });
    }

    fn stream(itag: u32, height: u32, bitrate: u32) -> VideoStream {
        serde_json::from_value(serde_json::json!({
            "url": format!("https://media.example/{itag}"), "itag": itag,
            "bitrate": bitrate, "average_bitrate": bitrate, "size": null,
            "index_range": null, "init_range": null, "duration_ms": null,
            "width": 0, "height": height, "fps": 30,
            "quality": format!("{height}p"), "hdr": false,
            "mime": "video/mp4; codecs=\"avc1.42001E, mp4a.40.2\"",
            "format": "mp4", "codec": "avc1", "drm_track_type": null, "drm_systems": [],
        }))
        .expect("a stream")
    }

    #[test]
    fn a_chosen_quality_caps_the_whole_file_stream() {
        let streams = [stream(18, 360, 500_000), stream(22, 720, 1_500_000)];
        let itag = |cap| whole_file_stream(&streams, cap).map(|stream| stream.itag);
        assert_eq!(itag(None), Some(22), "no cap takes the tallest");
        assert_eq!(
            itag(Some(480)),
            Some(18),
            "asking for 480p on a metered connection must not fetch 720p"
        );
        assert_eq!(
            itag(Some(1080)),
            Some(22),
            "a size the source lacks gets its best"
        );
        assert_eq!(
            itag(Some(0)),
            Some(18),
            "nothing under the cap: the smallest"
        );
        assert_eq!(whole_file_stream(&[], None).map(|s| s.itag), None);
    }
}
