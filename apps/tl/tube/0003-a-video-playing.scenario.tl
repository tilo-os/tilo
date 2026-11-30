/// A video's page on its own: a video whose stream YouTube has answered with, with its channel,
/// what people did with it, and what it says.
scenario "a video playing" -> Video {
    let yt = root YouTube
    yt.title = "YouTube"
    let c = yt.channels.insert(
        Channel(
            key: "UCveritasium",
            name: "Veritasium",
            handle: "@veritasium",
            subscribers: 16400000,
            verified: true,
            description: "An element of truth: science and engineering explained.",
        ),
    )
    yt.subscriptions.insert(Subscription(key: c.key, name: c.name))
    let v = yt.videos.insert(
        Video(
            key: "v-magnet",
            title: "Why every magnet you own is lying to you",
            channel_key: c.key,
            channel_name: c.name,
            views: 4310000,
            published: 2026-10-27T16:30Z,
            duration: 1342,
            description: "The field lines people draw are not what is there. Here is what is, and why it took four hundred years to draw it right.",
            likes: 310000,
            live: false,
            stream: "https://media.example/v-magnet.mp4",
            trending: true,
        ),
    )
    yt.history.insert(
        WatchEntry(
            key: v.key,
            title: v.title,
            channel_name: v.channel_name,
            member: .some(invoker),
            watched: now,
            progress: 0.4,
        ),
    )
    v
}
