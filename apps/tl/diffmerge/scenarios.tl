/// A two-way file comparison with added, removed, and modified blocks.
scenario "a two-way comparison" {
    let lib = root Library
    let s = lib.sessions.insert(
        Session(
            name: "config.toml",
            left_label: "config.old.toml",
            right_label: "config.new.toml",
            kinds: " m a r ",
            rows: 7,
            added: 1,
            removed: 1,
            modified: 1,
            compared: true,
        ),
    )
    s.blocks.insert(Block(first: 1, last: 1, kind: "modified", preview: "timeout_ms = 5000"))
    s.blocks.insert(Block(first: 3, last: 3, kind: "added", preview: "retry_backoff = true"))
    s.blocks.insert(Block(first: 5, last: 5, kind: "removed", preview: "debug_trace = true"))
    s.desks.insert(
        Desk(
            first: 0,
            left: [
                "[server]",
                "timeout_ms = 3000",
                "max_connections = 128",
                "",
                "tls = true",
                "debug_trace = true",
                "log_level = \"info\"",
            ],
            right: [
                "[server]",
                "timeout_ms = 5000",
                "max_connections = 128",
                "retry_backoff = true",
                "tls = true",
                "",
                "log_level = \"info\"",
            ],
            left_numbers: ["1", "2", "3", "", "4", "5", "6"],
            right_numbers: ["1", "2", "3", "4", "5", "", "6"],
        ),
    )
}
