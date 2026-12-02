//! Compiled modules: the entry's seal, the cache's exact key, and a runtime deserializing only
//! what this build's compiler made for the module it holds.

use super::*;

fn module() -> Vec<u8> {
    wat::parse_str(r#"(module (func (export "answer") (result i32) (i32.const 42)))"#).unwrap()
}

#[test]
fn an_entry_opens_only_for_the_module_it_was_made_for() {
    let wasm = module();
    let entry = seal(&wasm, b"compiled bytes");
    let opened = open(&entry).unwrap();
    assert_eq!(opened.serialized, b"compiled bytes");
    assert_eq!(opened.module, *blake3::hash(&wasm).as_bytes());
    assert_eq!(open_for(&entry, &wasm).unwrap(), b"compiled bytes");

    // Another module's entry is refused, whatever its body says.
    let other =
        wat::parse_str(r#"(module (func (export "answer") (result i32) (i32.const 7)))"#).unwrap();
    assert!(open_for(&entry, &other).is_err());

    // A body that does not match its digest is refused.
    let mut damaged = entry.clone();
    let last = damaged.len() - 1;
    damaged[last] ^= 0xff;
    assert_eq!(open(&damaged), Err("its digest does not match"));
    assert_eq!(open(b"not an entry"), Err("not a compiled module"));
}

#[cfg(feature = "compile")]
#[test]
fn the_cache_names_an_entry_by_its_module_and_engine() {
    let dir = tempfile::tempdir().unwrap();
    let cache = Cache::at(dir.path()).unwrap();
    let wasm = module();
    let name = cache.name(&wasm);
    assert!(name.starts_with(&format!("{}-", blake3::hash(&wasm).to_hex())));
    assert!(
        std::path::Path::new(&name)
            .extension()
            .is_some_and(|extension| extension == "cwasm")
    );
    // The engine's part of the name is the one wasmtime checks: two engines of one
    // configuration agree, and the entry is read back from disk by the second.
    let again = Cache::at(dir.path()).unwrap();
    assert_eq!(again.name(&wasm), name);
}

#[cfg(feature = "compile")]
#[test]
fn the_daemons_entry_deserializes_in_a_runtime_with_no_compiler() {
    let dir = tempfile::tempdir().unwrap();
    let cache = Cache::at(dir.path()).unwrap();
    let wasm = module();
    let entry = cache.ensure(&wasm).unwrap();
    let serialized = open_for(&entry, &wasm).unwrap();

    let runtime = runtime_engine().unwrap();
    // SAFETY: the entry is checked to be the one made for `wasm` by this build's
    // configuration; wasmtime checks the version, configuration and target again when it
    // deserializes it.
    let module = unsafe { wasmtime::Module::deserialize(&runtime, serialized) }.unwrap();
    assert!(module.exports().any(|export| export.name() == "answer"));

    // The second ask reads the entry the first wrote, rather than compiling again.
    assert_eq!(cache.ensure(&wasm).unwrap(), entry);
    assert_eq!(cache.kept(&wasm).unwrap(), entry);
}

#[cfg(feature = "compile")]
#[test]
fn an_entry_is_refused_by_an_engine_of_another_configuration() {
    let dir = tempfile::tempdir().unwrap();
    let cache = Cache::at(dir.path()).unwrap();
    let wasm = module();
    let entry = cache.ensure(&wasm).unwrap();
    let serialized = open_for(&entry, &wasm).unwrap();

    let mut other = config();
    other.consume_fuel(false);
    let runtime = wasmtime::Engine::new(&other).unwrap();
    // SAFETY: the bytes are a sealed entry, but of another configuration: wasmtime must refuse
    // them, which is what the key protects.
    assert!(unsafe { wasmtime::Module::deserialize(&runtime, serialized) }.is_err());
}

#[cfg(feature = "compile")]
#[test]
fn the_cache_compiles_parts_side_by_side_and_reports_a_bad_one() {
    let dir = tempfile::tempdir().unwrap();
    let cache = Cache::at(dir.path()).unwrap();
    let first = module();
    let second = wat::parse_str(r#"(module (func (export "b")))"#).unwrap();
    let broken = b"not wasm".to_vec();
    let entries = cache.ensure_all(&[&first, &second, &broken]);
    assert!(entries[0].is_ok());
    assert!(entries[1].is_ok());
    assert!(entries[2].is_err());
    assert_ne!(entries[0].as_ref().unwrap(), entries[1].as_ref().unwrap());
}

#[cfg(feature = "compile")]
#[test]
fn a_damaged_entry_is_compiled_again() {
    let dir = tempfile::tempdir().unwrap();
    let cache = Cache::at(dir.path()).unwrap();
    let wasm = module();
    let entry = cache.ensure(&wasm).unwrap();
    let path = dir.path().join(cache.name(&wasm));
    let mut damaged = entry.clone();
    let last = damaged.len() - 1;
    damaged[last] ^= 0xff;
    std::fs::write(&path, &damaged).unwrap();
    // The damaged entry is not used: the module is compiled again and a whole entry written.
    assert_eq!(cache.ensure(&wasm).unwrap(), entry);
    assert_eq!(std::fs::read(&path).unwrap(), entry);
}

/// A module of about the size an app's is: many small exported functions, which is what a
/// compiled program is made of.
#[cfg(feature = "compile")]
fn app_sized_module() -> Vec<u8> {
    let mut text = String::from("(module (memory (export \"memory\") 16)");
    for index in 0..1_200 {
        use std::fmt::Write as _;
        let _ = write!(
            text,
            "(func (export \"f{index}\") (param i32) (result i32) \
             (i32.add (local.get 0) (i32.const {index})))"
        );
    }
    text.push(')');
    wat::parse_str(text).unwrap()
}

/// The first open after an install: what the daemon's open path pays for a module the install
/// compiled (a cache read) beside one it did not (a compile).
///
/// The install compiles the modules of the package it installs, so an app already on the device
/// opens without compiling anything: the daemon's handover finds its entry and reads it. Before
/// that hook, the first open compiled every part on the handover that opened it.
#[cfg(feature = "compile")]
#[test]
fn an_install_writes_what_the_next_open_reads() {
    let dir = tempfile::tempdir().unwrap();
    let cache = Cache::at(dir.path()).unwrap();
    let wasm = app_sized_module();

    // Before: the module the install did not compile is compiled on the open that first runs it.
    let began = std::time::Instant::now();
    let entry = cache.ensure(&wasm).unwrap();
    let uncompiled = began.elapsed();

    // After: the install wrote the entry, and the open reads it.
    let began = std::time::Instant::now();
    let read = cache.ensure(&wasm).unwrap();
    let cached = began.elapsed();
    assert_eq!(read, entry);

    let began = std::time::Instant::now();
    let kept = kept_in(dir.path(), &wasm).expect("the install's entry is in the store");
    let lookup = began.elapsed();
    assert_eq!(kept, entry);

    println!(
        "\nfirst open after install, {}-byte module: compiled on the open {uncompiled:?}, \
         cache read {cached:?}, read-only lookup {lookup:?}\n",
        wasm.len()
    );
}

/// A child of this test binary, started by the cache's single-flight tests: it compiles the module
/// at `TILO_AOT_TEST_MODULE` into the cache at `TILO_AOT_TEST_DIR` once `TILO_AOT_TEST_GATE`
/// exists, and prints its process's compile count; or, with `TILO_AOT_TEST_MODE=hold`, it takes
/// the module's compile lock and waits to be killed. Not a test of its own.
#[cfg(feature = "compile")]
#[test]
#[ignore = "spawned by the cache's single-flight tests"]
fn a_child_process_compiles_or_holds_a_module() {
    use std::io::BufRead as _;
    if std::env::var_os("TILO_AOT_TEST_DIR").is_none() {
        // Run by hand (`--ignored`): it is a child's work, not a test.
        return;
    }
    let dir = std::env::var_os("TILO_AOT_TEST_DIR").expect("the parent names a cache directory");
    let module = std::env::var_os("TILO_AOT_TEST_MODULE").expect("the parent names a module");
    let wasm = std::fs::read(module).expect("the module reads");
    let cache = Cache::at(dir).expect("the cache opens");
    if std::env::var("TILO_AOT_TEST_MODE").as_deref() == Ok("hold") {
        let file = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(cache.dir().join(cache.lock_name(&wasm)))
            .expect("the entry's lock file opens");
        let _held = advisory_lock::FileLock::exclusive(file).expect("the entry's lock is taken");
        print!("\ntilaot-locked\n");
        let _ = std::io::stdin().lock().read_line(&mut String::new());
        return;
    }
    if let Some(gate) = std::env::var_os("TILO_AOT_TEST_GATE") {
        let gate = std::path::PathBuf::from(gate);
        while !gate.exists() {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }
    cache.ensure(&wasm).expect("the module compiles");
    print!("\ntilaot-compiled={}\n", compiles());
}

/// A child of this test binary, as the single-flight tests start one: the module and gate it is
/// given, its mode, and its output read by the caller.
#[cfg(feature = "compile")]
fn child(dir: &Path, module: &Path, mode: &str, gate: Option<&Path>) -> std::process::Child {
    use tilo_test_env::SpawnUnderEnvLock as _;

    let mut command = std::process::Command::new(std::env::current_exe().expect("the test binary"));
    command
        .args([
            "--exact",
            "tests::a_child_process_compiles_or_holds_a_module",
            "--ignored",
            "--nocapture",
        ])
        .env("TILO_AOT_TEST_DIR", dir)
        .env("TILO_AOT_TEST_MODULE", module)
        .env("TILO_AOT_TEST_MODE", mode)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    if let Some(gate) = gate {
        command.env("TILO_AOT_TEST_GATE", gate);
    }
    command.spawn_locked().expect("the child starts")
}

/// The module a test writes for the children, and the directory they compile it into.
#[cfg(feature = "compile")]
fn shared_module(work: &Path) -> std::path::PathBuf {
    let module = work.join("app.wasm");
    std::fs::write(&module, app_sized_module()).expect("the module writes");
    module
}

/// Every process that installs the same package compiles each module once between them, not once
/// each: a cold cache with the test family's processes starting together was a Cranelift compile
/// of every module per process, minutes of CPU for one that alone takes seconds.
#[cfg(feature = "compile")]
#[test]
fn concurrent_processes_compile_a_module_once() {
    const PROCESSES: usize = 8;
    let cache_dir = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let module = shared_module(work.path());
    let wasm = std::fs::read(&module).unwrap();
    // Every child warms its engine and then waits, so they ask for the same missing entry at once.
    let gate = work.path().join("go");
    #[allow(
        clippy::needless_collect,
        reason = "every child starts before the gate opens, so they ask for the missing entry together"
    )]
    let children: Vec<std::process::Child> = (0..PROCESSES)
        .map(|_| child(cache_dir.path(), &module, "compile", Some(&gate)))
        .collect();
    std::fs::write(&gate, b"").unwrap();
    let counts: Vec<u64> = children
        .into_iter()
        .map(|child| {
            let out = child.wait_with_output().expect("the child ends");
            let text = String::from_utf8(out.stdout).unwrap();
            assert!(
                out.status.success(),
                "a child failed: {}",
                String::from_utf8_lossy(&out.stderr)
            );
            let count = text
                .lines()
                .find_map(|line| line.strip_prefix("tilaot-compiled="))
                .expect("the child reports its compile count");
            count.parse().unwrap()
        })
        .collect();
    assert_eq!(
        counts.iter().filter(|count| **count == 1).count(),
        1,
        "one process compiled the module, the others read it: {counts:?}"
    );
    let cache = Cache::at(cache_dir.path()).unwrap();
    let entry = cache
        .kept(&wasm)
        .expect("the entry the compile wrote is whole");
    assert!(open_for(&entry, &wasm).is_ok());
}

/// A compile that dies holds no entry lock after it: the kernel releases the flock with the
/// process, so the next installer compiles the module instead of waiting forever. The entry is
/// renamed into place whole, so the dead compile left no half entry either.
#[cfg(feature = "compile")]
#[test]
fn a_compile_that_dies_releases_the_entry_lock() {
    let cache_dir = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let module = shared_module(work.path());
    let wasm = std::fs::read(&module).unwrap();
    let mut holder = child(cache_dir.path(), &module, "hold", None);
    {
        use std::io::BufRead as _;
        let stdout = holder.stdout.take().expect("the holder's output");
        let mut reader = std::io::BufReader::new(stdout);
        let mut line = String::new();
        loop {
            line.clear();
            assert_ne!(
                reader.read_line(&mut line).expect("the holder answers"),
                0,
                "the holder said it holds the lock"
            );
            if line.trim() == "tilaot-locked" {
                break;
            }
        }
    }
    // The holder has the entry's lock: another process waits on it.
    let lock = cache_dir
        .path()
        .join(Cache::at(cache_dir.path()).unwrap().lock_name(&wasm));
    assert!(matches!(
        advisory_lock::FileLock::try_open(&lock, advisory_lock::LockMode::Exclusive),
        Err(advisory_lock::TryLockError::WouldBlock)
    ));
    holder.kill().expect("the holder is killed");
    holder.wait().expect("the holder is gone");
    // The next installer takes the lock the dead process held and compiles the entry.
    assert!(
        advisory_lock::FileLock::try_open(&lock, advisory_lock::LockMode::Exclusive).is_ok(),
        "the dead holder's lock is released"
    );
    let cache = Cache::at(cache_dir.path()).unwrap();
    let began = compiles();
    let entry = cache.ensure(&wasm).expect("the module compiles");
    assert_eq!(
        compiles(),
        began + 1,
        "nothing kept the entry, so it compiled once"
    );
    assert!(open_for(&entry, &wasm).is_ok());
}

/// Work nobody waits on compiles a module without taking its turn: with the module's entry lock
/// and its stripe both held, as an open compiling it on demand holds them, the idle compile still
/// finishes, and the open then reads its entry rather than compiling again. An open therefore
/// never waits behind an idle compile, which holds neither.
#[cfg(all(feature = "compile", unix))]
#[test]
fn an_idle_compile_never_holds_up_an_open_of_the_same_module() {
    let dir = tempfile::tempdir().unwrap();
    let cache = std::sync::Arc::new(Cache::at(dir.path()).unwrap());
    let wasm = app_sized_module();
    std::fs::create_dir_all(dir.path()).unwrap();
    let lock = dir.path().join(cache.lock_name(&wasm));
    let held = advisory_lock::FileLock::open(&lock, advisory_lock::LockMode::Exclusive).unwrap();
    let turn = cache.stripe(&wasm).unwrap().lock().unwrap();

    let (done, finished) = std::sync::mpsc::channel();
    let idle = std::sync::Arc::clone(&cache);
    let module = wasm.clone();
    std::thread::spawn(move || done.send(idle.prepare(&module)).unwrap());
    let prepared = finished
        .recv_timeout(std::time::Duration::from_secs(60))
        .expect("the idle compile finished while the open held the module's turn")
        .unwrap();

    drop(turn);
    drop(held);
    // An entry compiled again is renamed into place as a new file: the same file means it was read.
    let entry = dir.path().join(cache.name(&wasm));
    let file = || std::os::unix::fs::MetadataExt::ino(&std::fs::metadata(&entry).unwrap());
    let written = file();
    assert_eq!(cache.ensure(&wasm).unwrap(), prepared);
    assert_eq!(file(), written, "the open read the idle compile's entry");
    // A module the cache holds is read, not compiled, by the idle pass too.
    assert_eq!(cache.prepare(&wasm).unwrap(), prepared);
    assert_eq!(file(), written);
}
