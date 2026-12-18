use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tilo_actions::remote::asked::{Asked, AskedBy, Offer, Resolve};
use tilo_device_identity::login::daemon::DeviceActions;
use tilo_device_identity::login::{OPEN_VAULT, RESOURCE, SEAL_VAULT, SIGN};
use tilo_test_env::hang_bound;

use crate::device::founding_tests::{followed_request, from_another_process};

const TEST: &str = "device::key_asks::tests::a_program_tilo_cannot_vouch_for_is_asked_before_the_device_key_is_used";

/// This test's own process dials the person-run daemon's socket itself, as a terminal's program
/// does: no linked shell and no app Tilo launched. Opening, saving and signing each wait for the
/// person's answer on their devices; a decline is refused in words and once allows one call.
/// What it was given is recorded under the program's name.
#[test]
fn a_program_tilo_cannot_vouch_for_is_asked_before_the_device_key_is_used() {
    let Some(profile) = crate::device::services::tests::isolated_root(TEST) else {
        return;
    };
    let running = crate::daemon::Running::start(&profile).unwrap();
    let daemon = running.services(Duration::from_secs(60)).unwrap();
    let asks = daemon.key_asks().expect("this computer keeps asked calls");
    let socket = running.native_socket().to_owned();
    let call = |action: &'static str, args: Value| {
        let actions = DeviceActions::at(&socket);
        std::thread::spawn(move || actions.ask_followed(action, args).map_err(|e| e.message))
    };
    let answer = |about: &str, resolution: Offer| person_answers(&asks, about, resolution);
    let vault = |name: &str, bytes: &str| json!({"salt": hex::encode([7; 32]), "account": "ada", name: bytes});

    // Saving, followed by its own id as a program does: the card names the program and what it
    // wants. Allowed once, it is saved, and read once: nobody reads it again by its id.
    let id = tilo_actions::InvocationId::new().0.to_string();
    let save = |wait_ms: u64| {
        let args = vault("plain", &hex::encode(b"hunter2"));
        let path = format!("{RESOURCE}#{SEAL_VAULT}");
        let call = json!({"path": path, "args": args, "invocation_id": id, "wait_ms": wait_ms});
        DeviceActions::at(&socket).tool("tilo_do", &call).unwrap().0
    };
    let waits = |answer: &Value| ["asked", "pending"].contains(&answer["status"].as_str().unwrap());
    assert!(waits(&save(0)), "a program's save waits for the person");
    // Another program naming the call the person is asked about asks a question of its own, and
    // its answer is never the call's.
    let theirs = json!({"message": hex::encode(b"theirs")});
    let theirs = followed_request(&format!("{RESOURCE}#{SIGN}"), &theirs, Some(&id), 0);
    from_another_process(&socket, &theirs, &id);
    answer("wants to sign", Offer::Decline);
    let asked = answer("wants to save", Offer::Approve);
    let program = super::super::local::program_of(Some(std::process::id()));
    assert!(matches!(&asked.facts.by, AskedBy::Program { name, .. } if *name == program));
    let (words, saving) = (&asked.facts.words, "wants to save the passwords you keep");
    assert!(words.contains(saving), "{words}");
    assert_eq!(asked.facts.choices, ["Allow once"]);
    let saved = save(5_000);
    let sealed = saved["result"]["sealed"].as_str().map(str::to_owned);
    let sealed = sealed.expect("allowed once, it is saved");
    let again = save(0);
    assert!(
        waits(&again) && again["result"].is_null(),
        "read twice: {again}"
    );
    answer("wants to save", Offer::Decline);

    // Opening asks again, as once covered one call: declined, it is refused in words.
    let opening = call(OPEN_VAULT, vault("sealed", &sealed));
    answer("wants to open", Offer::Decline);
    let refused = opening.join().unwrap().expect_err("declined");
    assert!(refused.contains("You didn't allow this"), "{refused}");

    // Signing as this computer asks, and the record names the program it signed for.
    let signing = call(SIGN, json!({"message": hex::encode(b"sign me")}));
    answer("wants to sign as this computer", Offer::Approve);
    let signed = signing.join().unwrap().expect("allowed once, it is signed");
    assert!(signed["signature"].is_string());
    let invocations = tilo_api::session::Here::invocations(&*daemon).unwrap();
    let recorded = invocations.listed(&asks.workspace).into_iter();
    let mut signed = recorded.filter(|kept| kept.request.target.address.action == SIGN);
    let by = signed.next().expect("the signature is recorded").caller;
    assert_eq!(by.handed_program(), Some(program.as_str()));
    running.stop().unwrap();
}

/// The person answers `resolution` on their devices to the question whose words hold `about`,
/// once `asks` asks it: what they were asked.
pub(crate) fn person_answers(asks: &super::KeyAsks, about: &str, resolution: Offer) -> Asked {
    let bound = Instant::now()
        .checked_add(hang_bound())
        .expect("the bound is a time");
    let asked = loop {
        let mut waiting = asks.store.waiting_in(&asks.workspace).into_iter();
        if let Some(waiting) = waiting.find(|it| it.asked.facts.words.contains(about)) {
            break waiting.asked;
        }
        assert!(Instant::now() < bound, "the person was asked");
        std::thread::sleep(Duration::from_millis(10));
    };
    let mut answer = Resolve::default();
    (answer.resolution, answer.choice) = (resolution, (resolution == Offer::Approve).then_some(0));
    let answered = asks.store.resolve(&asked.record, &asks.asking, &answer);
    let done = answered.wait_timeout(hang_bound());
    done.map_err(drop).unwrap().unwrap().unwrap();
    asked
}

/// What a program asking to work as the person's agent is asked with.
pub(crate) const AS_YOUR_AGENT: &str = "wants to work as your agent here";

const AGENT_TEST: &str = "device::key_asks::tests::a_program_tilo_cannot_vouch_for_is_asked_before_it_works_as_the_persons_agent";

/// This test's own process dials the person-run daemon's socket as an agent, as `tilo mcp` from a
/// terminal does: no linked shell and no app Tilo launched. It is served nothing until the person
/// answers on their devices: their no refuses it in words, and their yes lets it in.
#[test]
fn a_program_tilo_cannot_vouch_for_is_asked_before_it_works_as_the_persons_agent() {
    use std::io::{BufRead as _, Write as _};
    let Some(profile) = crate::device::services::tests::isolated_root(AGENT_TEST) else {
        return;
    };
    let running = crate::daemon::Running::start(&profile).unwrap();
    let daemon = running.services(Duration::from_secs(60)).unwrap();
    let asks = daemon.key_asks().expect("this computer keeps asked calls");
    let socket = running.native_socket().to_owned();
    let initialized = move || {
        let agent = std::os::unix::net::UnixStream::connect(&socket).unwrap();
        agent.set_read_timeout(Some(hang_bound())).unwrap();
        writeln!(&agent, "{}", tilo_api::daemon::AGENT_LINE).unwrap();
        let hello = json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
            "protocolVersion": "2025-06-18", "capabilities": {},
            "clientInfo": {"name": "Claude Code", "version": "1"}}});
        writeln!(&agent, "{hello}").unwrap();
        let mut line = String::new();
        std::io::BufReader::new(&agent)
            .read_line(&mut line)
            .unwrap();
        serde_json::from_str::<Value>(&line).unwrap()
    };

    // A connection that goes away without a stable process identity
    // leaves no approval behind for the next program to collect.
    for pid in [None, Some(u32::MAX)] {
        assert!(asks.let_in_within(pid, Duration::ZERO).is_err());
        assert!(
            asks.store.waiting_in(&asks.workspace).iter().all(|row| !row
                .asked
                .facts
                .words
                .contains(AS_YOUR_AGENT)),
            "the disconnected program's question should be gone"
        );
    }

    // A late answer follows the same live process to its next connection.
    // That connection consumes the answer, so the next one must ask again.
    let pid = std::process::id();
    if tilo_process::start_time(pid).is_some() {
        assert!(asks.let_in_within(Some(pid), Duration::ZERO).is_err());
        person_answers(&asks, AS_YOUR_AGENT, Offer::Approve);
        assert_eq!(
            initialized()["result"]["serverInfo"]["name"],
            "tilo-runtime"
        );
    }

    let declined = std::thread::spawn(initialized.clone());
    let asked = person_answers(&asks, AS_YOUR_AGENT, Offer::Decline);
    let program = super::super::local::program_of(Some(std::process::id()));
    assert!(matches!(&asked.facts.by, AskedBy::Program { name, .. } if *name == program));
    let refused = declined.join().unwrap();
    assert!(
        refused.get("result").is_none()
            && refused["error"]["message"]
                .as_str()
                .is_some_and(|words| words.contains("You didn't allow this")),
        "declined, the agent is refused in words and served nothing: {refused}"
    );

    let allowed = std::thread::spawn(initialized);
    person_answers(&asks, AS_YOUR_AGENT, Offer::Approve);
    let admitted = allowed.join().unwrap();
    assert_eq!(
        admitted["result"]["serverInfo"]["name"], "tilo-runtime",
        "let in, the agent is served: {admitted}"
    );
    running.stop().unwrap();
}
