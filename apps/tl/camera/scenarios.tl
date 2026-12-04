// Populated camera with recent captures and a scanned code.
scenario "a camera with recent captures" {
    invoke(
        register_capture(
            camera,
            SharedCapture(
                file: File.of_bytes("Harbour morning.jpg", Bytes.from_text("jpeg")),
                kind: .photo,
                ts: Time("2026-12-04T09:40:00Z"),
                w: 4032,
                h: 3024,
                facing: .back,
                label: "Harbour morning",
            ),
        ),
    )
    invoke(
        register_capture(
            camera,
            SharedCapture(
                file: File.of_bytes("Workshop clip.mp4", Bytes.from_text("mp4")),
                kind: .video,
                ts: Time("2026-12-04T09:50:00Z"),
                w: 1920,
                h: 1080,
                dur_ms: 14200,
                facing: .back,
                label: "Workshop clip",
            ),
        ),
    )
    invoke(record_scan(camera, "https://tilo.sh/docs"))
}
