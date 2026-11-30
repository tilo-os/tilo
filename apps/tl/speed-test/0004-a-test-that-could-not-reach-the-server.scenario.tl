/// A test that stopped: the server would not answer.
scenario "a test that could not reach the server" {
    speed_test.runs.insert(
        Run(phase: "error", error: "Could not reach the test server: connection refused"),
    )
}
