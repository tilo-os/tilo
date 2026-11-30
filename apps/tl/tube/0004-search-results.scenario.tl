/// What a search answers with: three channels, two playlists and videos, the way YouTube lists
/// them.
scenario "search results" -> YouTube {
    let yt = root YouTube
    yt.title = "YouTube"
    let mkbhd = yt.channels.insert(
        Channel(
            key: "UCmkbhd",
            name: "MKBHD",
            handle: "@mkbhd",
            subscribers: 19800000,
            verified: true,
            found_for: "phone reviews",
        ),
    )
    let studio = yt.channels.insert(
        Channel(
            key: "UCstudio",
            name: "Studio Phone Reviews",
            handle: "@studioreviews",
            subscribers: 148000,
            found_for: "phone reviews",
        ),
    )
    yt.channels.insert(
        Channel(
            key: "UCrepair",
            name: "Phone Repair Shop",
            handle: "@repairshop",
            subscribers: 31000,
            found_for: "phone reviews",
        ),
    )
    yt.videos.insert(
        Video(
            key: "v-phone",
            title: "The phone that finally lasts a week",
            channel_key: mkbhd.key,
            channel_name: mkbhd.name,
            views: 1840000,
            published: 2026-10-28T14:00Z,
            duration: 921,
            description: "A week of use, three days of battery.",
            likes: 96000,
            live: false,
            found_for: "phone reviews",
        ),
    )
    yt.videos.insert(
        Video(
            key: "v-budget",
            title: "The best phone under 300",
            channel_key: studio.key,
            channel_name: studio.name,
            views: 86000,
            published: 2026-10-27T11:00Z,
            duration: 1042,
            description: "Four phones, one week, and a decision.",
            likes: 4200,
            live: false,
            found_for: "phone reviews",
        ),
    )
    yt.playlists.insert(
        Playlist(
            key: "pl-phones",
            title: "Every phone reviewed this year",
            channel_key: mkbhd.key,
            channel_name: mkbhd.name,
            video_count: 41,
            found_for: "phone reviews",
        ),
    )
    yt.search_text = "phone reviews"
    yt.search_state = "done"
    yt
}
