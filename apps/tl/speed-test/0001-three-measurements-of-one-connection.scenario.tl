/// Three runs of one connection, the newest measure on the dial.
// ---------------------------------------------------------------- what people meet
scenario "three measurements of one connection" {
    record(speed_test, 14.1, 2.2, 584.6, 109.3, "Cloudflare at LHR", "Laptop")
    record(speed_test, 12.4, 1.8, 618.2, 112.9, "Cloudflare at LHR", "Laptop")
    record(speed_test, 11.8, 1.6, 642.7, 118.4, "Cloudflare at LHR", "Laptop")
    speed_test.runs.insert(
        Run(phase: "complete", live: 118.4, bytes: 12000000, server: "Cloudflare at LHR"),
    )
}
