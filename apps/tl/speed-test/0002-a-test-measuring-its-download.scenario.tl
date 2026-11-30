/// A test measuring its download, as a person watches the dial.
scenario "a test measuring its download" {
    speed_test.runs.insert(Run(phase: "download", live: 386.4, server: "Cloudflare at LHR"))
    speed_test.next_poll = .none
}
