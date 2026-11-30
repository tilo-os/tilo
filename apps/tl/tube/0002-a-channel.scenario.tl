/// One channel's page on its own: a channel with videos, followed, as a place on a canvas shows
/// it.
scenario "a channel" -> Channel {
    let yt = root YouTube
    yt.title = "YouTube"
    let c = yt.channels.insert(
        Channel(
            key: "UCmkbhd",
            name: "MKBHD",
            handle: "@mkbhd",
            subscribers: 19800000,
            verified: true,
            description: "Videos about technology, reviewed by someone who uses it every day.",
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
            description: "A week of use, three days of battery, and what that changes about the way you carry a phone.",
            likes: 96000,
            live: false,
        ),
    )
    yt.videos.insert(
        Video(
            key: "v-watch",
            title: "The watch that needs no winding",
            channel_key: c.key,
            channel_name: c.name,
            views: 2740000,
            published: 2026-10-24T15:00Z,
            duration: 688,
            description: "Six months with a watch that charges itself from the way you move.",
            likes: 148000,
            live: false,
        ),
    )
    c
}
