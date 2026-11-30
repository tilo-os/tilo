/// A slow connection: what makes even the newest podcast stutter.
scenario "a slow connection" {
    record(speed_test, 120.0, 20.0, 9.4, 1.2, "Cloudflare at FRA", "Old laptop")
    speed_test.runs.insert(
        Run(phase: "complete", live: 1.2, bytes: 12000000, server: "Cloudflare at FRA"),
    )
}
