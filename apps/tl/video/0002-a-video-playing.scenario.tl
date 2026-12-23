/// The file handler lands directly on the chosen clip, even on a phone.
scenario "a video playing" -> Clip {
    let clip = invoke(
        open_video(
            library,
            File.of_bytes("Morning Ferry to the North Inlet.mp4", Bytes.from_text("mp4")),
        ),
    )
    invoke(found_tracks(clip, [], [], ["Pier", "Crossing", "Arrival"], [0.0, 42.0, 125.0]))
    invoke(add_bookmark(library, clip, 68.0, "Harbour approach"))
    clip
}
