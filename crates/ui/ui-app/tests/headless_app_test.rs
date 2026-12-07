//! Test environment checks for headless apps.

use tilo_test_env::TestEnv;

#[test]
fn an_environment_gives_the_app_a_home_and_a_clock_instead_of_the_developers_machine() {
    let env = TestEnv::new()
        .unwrap()
        .with_files(&[("notes/Todo.md", b"buy milk".as_slice())])
        .unwrap();
    assert_eq!(
        std::fs::read_to_string(env.join("notes/Todo.md")).unwrap(),
        "buy milk",
        "a fixture the test wrote is where the app looks for it",
    );
    assert!(
        !env.network().external_allowed(),
        "a test reaches no host it did not name",
    );
    assert_eq!(
        env.today(),
        env.clock().local().date(),
        "the day a test asserts on is the day its clock reads",
    );
}
