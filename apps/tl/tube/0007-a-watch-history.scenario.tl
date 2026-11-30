/// The watch history on its own: three videos watched, two of them left part way, as a place on
/// a canvas shows it.
scenario "a watch history" -> WatchEntry {
    let yt = root YouTube
    yt.title = "YouTube"
    let mkbhd = yt.channels.insert(
        Channel(
            key: "UCmkbhd",
            name: "MKBHD",
            handle: "@mkbhd",
            subscribers: 19800000,
            verified: true,
        ),
    )
    let phone = yt.videos.insert(
        Video(
            key: "v-phone",
            title: "The phone that finally lasts a week",
            channel_key: mkbhd.key,
            channel_name: mkbhd.name,
            views: 1840000,
            published: 2026-10-28T14:00Z,
            duration: 921,
            likes: 96000,
        ),
    )
    let watch = yt.videos.insert(
        Video(
            key: "v-watch",
            title: "The watch that needs no winding",
            channel_key: mkbhd.key,
            channel_name: mkbhd.name,
            views: 2740000,
            published: 2026-10-24T15:00Z,
            duration: 688,
            likes: 148000,
        ),
    )
    let laptop = yt.videos.insert(
        Video(
            key: "v-laptop",
            title: "A week with the quiet laptop",
            channel_key: mkbhd.key,
            channel_name: mkbhd.name,
            views: 910000,
            published: 2026-10-20T11:00Z,
            duration: 1104,
            likes: 41000,
        ),
    )
    let mine = invoker
    let watched = now
    yt.history.insert(
        WatchEntry(
            key: phone.key,
            title: phone.title,
            channel_name: phone.channel_name,
            member: .some(mine),
            watched: watched,
            progress: 0.35,
        ),
    )
    yt.history.insert(
        WatchEntry(
            key: watch.key,
            title: watch.title,
            channel_name: watch.channel_name,
            member: .some(mine),
            watched: watched,
            progress: 0.0,
        ),
    )
    let entry = yt.history.insert(
        WatchEntry(
            key: laptop.key,
            title: laptop.title,
            channel_name: laptop.channel_name,
            member: .some(mine),
            watched: watched,
            progress: 0.72,
        ),
    )
    entry
}
