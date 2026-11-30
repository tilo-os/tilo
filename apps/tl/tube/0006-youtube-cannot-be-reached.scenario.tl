/// YouTube that cannot be reached: the feed under the notice is what was last fetched, and the
/// notice says why in YouTube's words.
scenario "YouTube cannot be reached" -> YouTube {
    let yt = root YouTube
    yt.title = "YouTube"
    let c = yt.channels.insert(
        Channel(
            key: "UCmkbhd",
            name: "MKBHD",
            handle: "@mkbhd",
            subscribers: 19800000,
            verified: true,
        ),
    )
    yt.subscriptions.insert(Subscription(key: c.key, name: c.name))
    yt.videos.insert(
        Video(
            key: "v-phone",
            title: "The phone that finally lasts a week",
            channel_key: c.key,
            channel_name: c.name,
            views: 1840000,
            published: 2026-10-28T14:00Z,
            duration: 921,
            likes: 96000,
        ),
    )
    yt.videos.insert(
        Video(
            key: "v-camera",
            title: "Three cameras, one question",
            channel_key: c.key,
            channel_name: c.name,
            views: 963000,
            published: 2026-10-25T14:00Z,
            duration: 1148,
            likes: 51000,
        ),
    )
    yt.online = false
    yt.trouble = "connection refused"
    yt
}
