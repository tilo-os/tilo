//! The recorded answers a test or walk build's YouTube connector serves instead of asking the
//! live service: the same answers every time, from a fixture embedded read-only in this library
//! (`include_str!`), so nothing is fetched and the connector runs with no network at all.
//!
//! This module is compiled in only under `recorded`, which only a test or walk build turns on
//! (never a release). The fixture names the app's own media (`pkg:media/clip.wav`) where a video
//! plays from, so the player reads the clip the package ships rather than a stream.

use std::collections::BTreeMap;

use tilolang_youtube::{
    Branding, CaptionsPage, ChannelPage, CommentsPage, NextPage, PlaylistPage, Scripted,
    SearchPage, SegmentPage, TrendingPage, Votes,
};

/// The recording, as a fixture beside this source: read-only, compiled in.
const RECORDING: &str = include_str!("../fixtures/recording.json");

/// A caption page, keyed in the fixture by its video and the language asked for (empty for the
/// tracks alone), since a fixture's object keys cannot be a pair.
#[derive(Debug, serde::Deserialize)]
struct CaptionEntry {
    key: String,
    #[serde(default)]
    language: String,
    page: CaptionsPage,
}

/// The fixture's shape, moved into a [`Scripted`]: every part but its captions is the service's own
/// map, and captions come as a list so a fixture can spell each page's key and language.
#[derive(Debug, Default, serde::Deserialize)]
#[serde(default)]
struct Recording {
    searches: BTreeMap<String, SearchPage>,
    channels: BTreeMap<String, ChannelPage>,
    playlists: BTreeMap<String, PlaylistPage>,
    trending: TrendingPage,
    streams: BTreeMap<String, String>,
    comments: BTreeMap<String, CommentsPage>,
    segments: BTreeMap<String, SegmentPage>,
    branding: BTreeMap<String, Branding>,
    votes: BTreeMap<String, Votes>,
    captions: Vec<CaptionEntry>,
    next: BTreeMap<String, NextPage>,
}

/// The recorded service, built fresh from the embedded fixture.
///
/// # Panics
/// The fixture is this library's own and is checked by a test; a build that cannot read it is
/// broken, not a runtime condition.
#[must_use]
pub fn service() -> Scripted {
    let recording: Recording =
        serde_json::from_str(RECORDING).expect("the recorded YouTube fixture");
    let mut captions = BTreeMap::new();
    for entry in recording.captions {
        captions.insert((entry.key, entry.language), entry.page);
    }
    Scripted {
        searches: recording.searches,
        channels: recording.channels,
        playlists: recording.playlists,
        trending: recording.trending,
        streams: recording.streams,
        comments: recording.comments,
        segments: recording.segments,
        branding: recording.branding,
        votes: recording.votes,
        captions,
        next: recording.next,
    }
}

#[cfg(test)]
mod tests {
    use super::service;
    use tilolang_youtube::Service;

    /// The fixture reads, and the walk's search finds the video its steps name.
    #[test]
    fn the_recording_answers_the_walk_search() {
        let service = service();
        let found = service
            .search("lofi hip hop", &Default::default())
            .expect("the search is recorded");
        assert!(
            found
                .videos
                .iter()
                .any(|video| video.title.starts_with("lofi hip hop radio")),
            "the recorded search names the video the walk opens: {:?}",
            found.videos.iter().map(|v| &v.title).collect::<Vec<_>>()
        );
        let key = &found.videos[0].key;
        assert_eq!(
            service.stream(key, "auto").expect("the video plays"),
            "pkg:media/clip.wav",
            "the video plays from the clip the package ships, so no network is asked"
        );
    }
}
