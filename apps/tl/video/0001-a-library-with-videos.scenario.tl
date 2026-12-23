// Populated library with clips, a playlist, watch later, and bookmarks.
scenario "a library with videos" {
    let c1 = invoke(open_video(library, File.of_bytes("Morning Ferry.mp4", Bytes.from_text("mp4"))))
    let c2 = invoke(
        open_video(library, File.of_bytes("Workshop Demo.webm", Bytes.from_text("webm"))),
    )
    let pl = invoke(create_playlist(library, "Field recordings"))
    invoke(add_to_playlist(library, pl, c1))
    invoke(add_to_watch_later(library, c2))
    invoke(add_bookmark(library, c1, 42.0, "Harbour approach"))
    invoke(
        found_tracks(
            c1,
            ["English (Stereo)", "Commentary"],
            ["English", "Deutsch"],
            ["Intro", "Crossing", "Arrival"],
            [0.0, 42.0, 125.0],
        ),
    )
}
