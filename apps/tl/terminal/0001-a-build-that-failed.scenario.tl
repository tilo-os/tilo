// ---------------------------------------------------------------- scenarios
scenario "a build that failed" {
    let s = root Session
    s.target = "environment"
    s.state = .elsewhere
    s.shell = "shell-elsewhere"
    s.device = "another-device"
    s.commands.insert(
        Command(
            command: "cargo test",
            cwd: "/home/ada/src/tilo",
            environment: "environment",
            started_ms: 1000,
            ended_ms: 9000,
            exit: 101,
            output: Bytes.from_text(
                "running 2 tests\ntest parse::reads_a_line ... ok\ntest parse::reads_a_long_line ... FAILED\n\nfailures:\n    parse::reads_a_long_line\n\ntest result: FAILED. 1 passed; 1 failed",
            ),
            tool: "cargo",
            items: [
                CommandItem(
                    kind: .test_passed,
                    text: "parse::reads_a_line",
                    code: "parse::reads_a_line",
                ),
                CommandItem(
                    kind: .test_failed,
                    text: "parse::reads_a_long_line",
                    path: "src/parse.rs",
                    line: 88,
                    column: 5,
                    code: "parse::reads_a_long_line",
                ),
            ],
        ),
    )
    s.commands.insert(
        Command(
            command: "git status --short",
            cwd: "/home/ada/src/tilo",
            environment: "environment",
            started_ms: 10000,
            ended_ms: 10100,
            output: Bytes.from_text(" M src/parse.rs"),
        ),
    )
}
