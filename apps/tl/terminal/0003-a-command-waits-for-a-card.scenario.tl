scenario "a command waits for a card" {
    let s = root Session
    s.target = "environment"
    s.state = .elsewhere
    s.shell = "shell-elsewhere"
    s.device = "another-device"
    s.held = "\{\"title\":\"This needs a Linux machine.\",\"url\":\"https://tilo.sh/billing\"\}"
}
