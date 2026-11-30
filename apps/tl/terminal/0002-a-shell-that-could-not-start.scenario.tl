scenario "a shell that could not start" {
    let s = root Session
    s.target = "environment"
    s.state = .failed
    s.trouble = "The workspace's machine is not running. Start it in Settings, then try again."
}
