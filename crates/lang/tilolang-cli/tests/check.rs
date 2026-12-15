//! `tilolang check`: every package in `apps/tl` and `examples/apps` checks clean, the platform's
//! packages it uses (`use so.tilo.device`) found as `build` and `layout-check` find them; what
//! `--write-ids` writes is what a check calls current.

use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use tilo_test_env::SpawnUnderEnvLock as _;

use crate::support::{copy_package, packages};

/// The built-in packages and the examples people start an app from (`examples/apps`) alike.
#[test]
fn every_package_in_apps_tl_checks_clean() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let mut dirs: Vec<_> = ["apps/tl", "examples/apps"]
        .into_iter()
        .flat_map(|root| std::fs::read_dir(repo.join(root)).unwrap())
        .map(|entry| entry.unwrap().path())
        // A tilolang package is a directory of `.tl` files; a native app beside them (the session's
        // committed `surface.toml`) is what packages `use`, not one to check.
        .filter(|path| tilolang::source::source_paths(path).is_ok_and(|files| !files.is_empty()))
        .collect();
    dirs.sort();
    assert!(dirs.iter().any(|dir| dir.ends_with("shell")), "{dirs:?}");
    assert!(
        dirs.iter().any(|dir| dir.ends_with("shared-checklist")),
        "{dirs:?}"
    );
    let mut failed = Vec::new();
    for dir in &dirs {
        let output = Command::new(env!("CARGO_BIN_EXE_tilolang"))
            .arg("check")
            .arg(dir)
            .output_locked()
            .unwrap();
        if !output.status.success() {
            failed.push(format!(
                "{}: {}\n{}",
                dir.display(),
                output.status,
                String::from_utf8_lossy(&output.stderr)
            ));
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

/// A workspace's own actions are an app a package `use`s, read from the surface its service
/// publishes: `check` compiles a call of one with no workspace running.
#[test]
fn a_workspace_action_checks_without_a_workspace_running() {
    let scratch = tempfile::tempdir().unwrap();
    let dir = scratch.path().join("inviter");
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(
        dir.join("app.tl"),
        "app test.inviter \"Inviter\"\n\nuse tilo.workspace as ws\n\n\
         action invite_editor() {\n    ws.invite(role: \"editor\")\n}\n",
    )
    .unwrap();
    track(scratch.path());
    // The ids lock and the source catalogue are written first, as a new package's are.
    let (written, said) = check(&dir, true);
    assert!(written, "{said}");
    let (passed, said) = check(&dir, false);
    assert!(passed, "{said}");
}

/// Packages load into one registry, which refuses an id two of them declare, so a check refuses
/// ids that another app's tracked lock holds: it names both apps, every clashing id of a lock on
/// one line, and says what to do with the lock. A lock the package holds all of another's ids of
/// is a copy, and a copy is deleted whole; the copy's own lock is left alone, and a plain check
/// refuses it too.
#[test]
fn a_copied_lock_is_refused_at_the_draw_point() {
    let scratch = tempfile::tempdir().unwrap();
    let tree = scratch.path().join("tree");
    let counter = tree.join("apps/tl/counter");
    copy_package(&packages().join("counter"), &counter);
    // A second app holding the counter's ids: `examples/apps` is a root a check must read.
    let (again, before) = copied_lock(&tree, "examples/apps/again");

    let (passed, said) = check(&again, true);
    assert!(!passed, "the two apps share ids:\n{said}");
    assert!(said.contains("so.tilo.again"), "{said}");
    assert!(said.contains("so.tilo.lang.counter"), "{said}");
    let held: Vec<String> = tilolang::IdsLock::parse(&before)
        .unwrap()
        .entries()
        .map(|(_, id)| id.to_owned())
        .collect();
    let lines: Vec<&str> = said
        .lines()
        .filter(|line| line.contains("are also"))
        .collect();
    assert_eq!(lines.len(), 1, "one lock is one line:\n{said}");
    let line = lines[0];
    for id in &held {
        assert!(line.contains(id), "the line names `{id}`:\n{line}");
    }
    assert!(line.contains("a copy: delete it whole"), "{line}");
    assert_eq!(
        std::fs::read_to_string(again.join("app.ids")).unwrap(),
        before,
        "a refusal writes nothing"
    );

    let (passed, said) = check(&again, false);
    assert!(
        !passed && said.contains("so.tilo.lang.counter"),
        "a plain check refuses the copy too:\n{said}"
    );
    // Seen from the other side: the copy is in `examples/apps`, so checking the app it copies
    // reads it, and the example is another app's lock.
    let (passed, said) = check(&counter, false);
    assert!(
        !passed && said.contains("so.tilo.again"),
        "an example's lock is read when another app is checked:\n{said}"
    );

    // A lock holding one of the counter's ids is not a copy, and the line says how to fix it.
    std::fs::remove_dir_all(&again).unwrap();
    let taken = id_of(&counter, "increment@Counter");
    let partial = tree.join("apps/tl/partial");
    std::fs::create_dir_all(&partial).unwrap();
    std::fs::write(
        partial.join("app.ids"),
        format!("# tilolang ids: generated, commit it.\nadd = {taken}\nmine = zzzzzzzz\n"),
    )
    .unwrap();
    track(&tree);
    let (passed, said) = check(&counter, true);
    assert!(
        !passed && said.contains("remove their lines from app.ids"),
        "a lock holding one of its ids is not a copy:\n{said}"
    );
    assert!(!said.contains("a copy: delete it whole"), "{said}");
}

/// A tracked lock that does not parse fails the check, naming the file and what is wrong with it,
/// rather than dropping out of the comparison and letting a copy through.
#[test]
fn a_lock_that_does_not_parse_fails_the_check() {
    let scratch = tempfile::tempdir().unwrap();
    let tree = scratch.path().join("tree");
    let counter = tree.join("apps/tl/counter");
    copy_package(&packages().join("counter"), &counter);
    let broken = tree.join("apps/tl/broken/app.ids");
    std::fs::create_dir_all(broken.parent().unwrap()).unwrap();
    std::fs::write(&broken, "<<<<<<< HEAD\nincrement = abcdefgh\n=======\n").unwrap();
    track(&tree);

    let (passed, said) = check(&counter, true);
    assert!(!passed, "a lock that does not parse is refused:\n{said}");
    assert!(
        said.contains("apps/tl/broken/app.ids"),
        "names the lock:\n{said}"
    );
    assert!(said.contains("expected `name = id`"), "says why:\n{said}");
    assert!(
        !said.contains("also"),
        "a broken lock is not a clash:\n{said}"
    );

    std::fs::remove_dir_all(broken.parent().unwrap()).unwrap();
    track(&tree);
    let (passed, said) = check(&counter, true);
    assert!(
        passed,
        "the package writes once the broken lock is gone:\n{said}"
    );
}

/// A package staged out of the checkout, as the commit hook stages it, is compared with the
/// checkout it names: the copy holds the counter's ids and the tree's counter is what they are.
#[test]
fn a_staged_package_is_compared_with_the_checkout_the_hook_names() {
    let scratch = tempfile::tempdir().unwrap();
    let tree = scratch.path().join("tree");
    let counter = tree.join("apps/tl/counter");
    copy_package(&packages().join("counter"), &counter);
    let (copied, _) = copied_lock(&tree, "apps/tl/copied");
    let staged = scratch.path().join("staged");
    staged_ids_package(&tree, "apps/tl/copied", &staged);

    let staged_dir = staged.join("apps/tl/copied");
    let output = Command::new(env!("CARGO_BIN_EXE_tilolang"))
        .args(["check", "--write-ids"])
        .arg(&staged_dir)
        .arg("--path")
        .arg(tree.join("apps/tl"))
        .arg("--checkout")
        .arg(&tree)
        .current_dir(&staged)
        .output_locked()
        .unwrap();
    let said = String::from_utf8_lossy(&output.stderr);
    assert!(
        !output.status.success(),
        "the staged copy shares the counter's ids:\n{said}"
    );
    assert!(said.contains("so.tilo.lang.counter"), "{said}");
    assert!(
        said.contains("a copy: delete it whole"),
        "the staged lock is a copy:\n{said}"
    );
    assert_eq!(
        std::fs::read_to_string(staged_dir.join("app.ids")).unwrap(),
        std::fs::read_to_string(copied.join("app.ids")).unwrap(),
        "a refusal writes nothing"
    );
    // A checkout named below its top narrows nothing.
    let below = Command::new(env!("CARGO_BIN_EXE_tilolang"))
        .args(["check", "--write-ids"])
        .arg(&staged_dir)
        .arg("--checkout")
        .arg(tree.join("apps"))
        .current_dir(&staged)
        .output_locked()
        .unwrap();
    let said = String::from_utf8_lossy(&below.stderr);
    assert!(
        !below.status.success() && said.contains("not the top of its checkout"),
        "a checkout below the top narrows nothing:\n{said}"
    );
}

/// A check that cannot list the checkout refuses to write an id it could not compare; a check
/// that writes nothing still checks. The package is staged as the hook stages it, which is where
/// an unchecked write would land.
#[test]
fn a_staged_package_whose_checkout_cannot_be_listed_refuses_to_write() {
    let scratch = tempfile::tempdir().unwrap();
    let tree = scratch.path().join("tree");
    copy_package(&packages().join("counter"), &tree.join("apps/tl/counter"));
    track(&tree);
    let staged = scratch.path().join("staged");
    staged_ids_package(&tree, "apps/tl/counter", &staged);
    let staged_dir = staged.join("apps/tl/counter");

    let no_git = scratch.path().join("no-git");
    std::fs::create_dir(&no_git).unwrap();
    let run = |write: bool| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_tilolang"));
        command
            .arg("check")
            .arg(&staged_dir)
            .arg("--path")
            .arg(tree.join("apps/tl"))
            .current_dir(&staged)
            .env("PATH", no_git.display().to_string());
        if write {
            command.arg("--write-ids").arg("--checkout").arg(&tree);
        }
        command.output_locked().unwrap()
    };
    let plain = run(false);
    assert!(
        plain.status.success(),
        "a check that writes nothing still checks:\n{}",
        String::from_utf8_lossy(&plain.stderr)
    );
    let before = std::fs::read_to_string(staged_dir.join("app.ids")).unwrap();
    let written = run(true);
    let said = String::from_utf8_lossy(&written.stderr);
    assert!(
        !written.status.success(),
        "an id it cannot compare is not written:\n{said}"
    );
    assert!(
        said.contains("not in a git checkout") && said.contains("git is not installed"),
        "the refusal names git:\n{said}"
    );
    assert_eq!(
        std::fs::read_to_string(staged_dir.join("app.ids")).unwrap(),
        before,
        "a refused write writes nothing"
    );
}

/// "Outside a checkout" is git's exit status, not its message, which git translates: a refusal in
/// another language still leaves a check of the package with nothing to compare, and neither a
/// check nor its write fails because of it.
#[test]
fn a_translated_git_message_is_still_outside_a_checkout() {
    let scratch = tempfile::tempdir().unwrap();
    let tree = scratch.path().join("tree");
    let counter = tree.join("apps/tl/counter");
    copy_package(&packages().join("counter"), &counter);
    track(&tree);
    let bin = scratch.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    let git = bin.join("git");
    std::fs::write(
        &git,
        "#!/bin/sh\necho 'Kein Git-Repository (oder eines der Elternverzeichnisse): .git' >&2\nexit 128\n",
    )
    .unwrap();
    std::fs::set_permissions(&git, std::fs::Permissions::from_mode(0o755)).unwrap();
    let path = format!(
        "{}:{}",
        bin.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let run = |write: bool| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_tilolang"));
        command.arg("check").arg(&counter).env("PATH", &path);
        if write {
            command.arg("--write-ids");
        }
        command.output_locked().unwrap()
    };
    let plain = run(false);
    assert!(
        plain.status.success(),
        "a translated refusal is still outside a checkout:\n{}",
        String::from_utf8_lossy(&plain.stderr)
    );
    let written = run(true);
    assert!(
        written.status.success(),
        "a package in no checkout writes without a list:\n{}",
        String::from_utf8_lossy(&written.stderr)
    );
}

/// A lock under a `tests` directory is a fixture holding its test's ids, not another app's, and
/// an app named `tests` under `apps/tl` is an app: the tracked list is the checkout's, so neither
/// is guessed from a directory walk.
#[test]
fn a_fixture_under_tests_is_not_another_apps_lock() {
    let scratch = tempfile::tempdir().unwrap();
    let tree = scratch.path().join("tree");
    let counter = tree.join("apps/tl/counter");
    copy_package(&packages().join("counter"), &counter);
    let fixture = tree.join("crates/x/tests/before");
    copy_package(&packages().join("counter"), &fixture);
    rename_app(&fixture, "so.tilo.before");
    track(&tree);
    let (passed, said) = check(&counter, true);
    assert!(passed, "a fixture is not another app's lock:\n{said}");

    let named = tree.join("apps/tl/tests");
    copy_package(&packages().join("counter"), &named);
    rename_app(&named, "so.tilo.tests");
    track(&tree);
    let (passed, said) = check(&counter, true);
    assert!(
        !passed && said.contains("so.tilo.tests"),
        "an app named `tests` is an app:\n{said}"
    );
}

/// A freshly drawn id equal to an id the library retired is refused; one equal to another app's
/// retired id is not, and an id the package's own lock already holds is published data under it
/// and is kept.
#[test]
fn a_drawn_id_is_compared_with_the_libraries_retired_ids() {
    struct Sequence(u64);
    impl tilolang::Entropy for Sequence {
        fn next_u64(&mut self) -> u64 {
            self.0 += 1;
            self.0
        }
    }
    let scratch = tempfile::tempdir().unwrap();
    let tree = scratch.path().join("tree");
    let drawn = tree.join("apps/tl/drawn");
    std::fs::create_dir_all(&drawn).unwrap();
    std::fs::write(
        drawn.join("app.tl"),
        "app so.tilo.drawn \"Drawn\"\n\ntype Drawn {\n    name: Text\n}\n",
    )
    .unwrap();
    let built = tilolang::source::compile_package(&drawn, &[], &[], &mut Sequence(1))
        .unwrap()
        .remove(0);
    let id = built
        .compiled
        .ids
        .entries()
        .next()
        .expect("the package's first id")
        .1
        .to_owned();
    let retired_lock = |rel: &str, app: &str| {
        let lock = tree.join(rel);
        std::fs::create_dir_all(&lock).unwrap();
        std::fs::write(lock.join("app.tl"), format!("app {app} \"Retired\"\n")).unwrap();
        std::fs::write(
            lock.join("app.ids"),
            format!("# tilolang ids: generated, commit it.\n# retired\nold = {id}\n"),
        )
        .unwrap();
    };
    retired_lock(tilolang::stdlib::IN_TREE, "tilo.std");
    retired_lock("apps/tl/other", "so.tilo.other");
    track(&tree);
    let refused = tilolang::source::write_ids_checked(&built, None).unwrap_err();
    assert!(
        refused.contains("tilo.std") && refused.contains(&id),
        "{refused}"
    );

    // The same id retired by another app's lock is that app's to keep.
    std::fs::remove_dir_all(tree.join(tilolang::stdlib::IN_TREE)).unwrap();
    track(&tree);
    assert!(
        tilolang::source::write_ids_checked(&built, None).unwrap(),
        "another app's retired id is not the library's"
    );

    // An id the package's lock already holds is published data under it: the library retiring it
    // later does not make the package redraw.
    let held = tilolang::source::read_ids(&drawn).unwrap();
    assert_eq!(held.get("Drawn"), Some(id.as_str()));
    std::fs::create_dir_all(tree.join(tilolang::stdlib::IN_TREE)).unwrap();
    std::fs::write(
        tree.join(tilolang::stdlib::IN_TREE).join("app.ids"),
        format!("# tilolang ids: generated, commit it.\n# retired\nold = {id}\n"),
    )
    .unwrap();
    std::fs::write(
        tree.join(tilolang::stdlib::IN_TREE).join("app.tl"),
        "app tilo.std \"Standard library\"\n",
    )
    .unwrap();
    std::fs::remove_dir_all(tree.join("apps/tl/other")).unwrap();
    track(&tree);
    let written = tilolang::source::write_ids_checked(&built, None).unwrap();
    assert!(!written, "the lock already holds its ids");
}

/// A word the source stops saying is reported in every translation of it, and writing the ids lock
/// writes no catalogue: the build writes the source catalogue from the sources, and a translation is
/// its translator's to edit.
#[test]
fn a_word_the_source_dropped_is_reported_until_its_translation_drops_it() {
    let scratch = tempfile::tempdir().unwrap();
    let dir = scratch.path().join("counter");
    copy_package(&packages().join("counter"), &dir);
    drop_decrement(&dir);
    // A package commits no source catalogue: its words are its sources' alone.
    let source = dir.join("locales/en-US.ftl");
    let key = format!("d-{}", id_of(&dir, "decrement@Counter"));
    track(scratch.path());

    let (passed, stderr) = check(&dir, false);
    assert!(!passed, "the German translation still says it:\n{stderr}");
    assert!(
        stderr.contains(&format!(
            "locales/de-DE.ftl translates words the source does not have: {key}"
        )),
        "{stderr}"
    );

    // Writing the ids lock retires the action's id and writes no catalogue.
    let (passed, stderr) = check(&dir, true);
    assert!(!passed, "the translation still says it:\n{stderr}");
    assert!(
        !source.exists(),
        "writing writes no source catalogue:\n{stderr}"
    );

    // Its translator drops the word, and every word left is the source's.
    let german = dir.join("locales/de-DE.ftl");
    let translated = std::fs::read_to_string(&german).unwrap();
    let dropped: String = translated
        .split("\n\n")
        .filter(|block| !block.lines().any(|line| line.starts_with(&key)))
        .collect::<Vec<_>>()
        .join("\n\n");
    std::fs::write(&german, dropped).unwrap();
    let (passed, stderr) = check(&dir, false);
    assert!(passed, "every translated word is the source's:\n{stderr}");
}

/// What a check reports of a translation depends on the committed files alone: two writes that
/// each mint a fresh id for a message the lock lacks report the same stale words.
#[test]
fn a_stale_words_report_is_the_same_however_ids_are_minted() {
    let scratch = tempfile::tempdir().unwrap();
    let dir = scratch.path().join("counter");
    copy_package(&packages().join("counter"), &dir);
    drop_decrement(&dir);
    // A message the committed lock does not hold yet: the write below minting its id afresh is
    // what the report must not depend on.
    let source = dir.join("app.tl");
    let text = std::fs::read_to_string(&source).unwrap();
    std::fs::write(
        &source,
        format!("{text}\n/// A mark the package keeps, a word the lock lacks.\ntype Mark (label: \"Mark\") {{\n    name: Text\n}}\n"),
    )
    .unwrap();
    let stale = |said: &str| {
        said.lines()
            .filter(|line| line.contains("translates words the source does not have"))
            .collect::<Vec<_>>()
            .join("\n")
    };
    track(scratch.path());
    let (_, first) = check(&dir, true);
    let (_, second) = check(&dir, true);
    assert!(
        !stale(&first).is_empty(),
        "the dropped word is reported:\n{first}"
    );
    assert_eq!(
        stale(&first),
        stale(&second),
        "the report is the same before and after the minted id is committed:\n{first}\n---\n{second}"
    );
}

/// A word no message of the source has ever had is its translator's own mistake: writing the ids
/// lock leaves it where its translator put it, and it stays reported until they remove it.
#[test]
fn writing_the_ids_lock_keeps_a_translations_own_word_reported() {
    let scratch = tempfile::tempdir().unwrap();
    let dir = scratch.path().join("counter");
    copy_package(&packages().join("counter"), &dir);
    drop_decrement(&dir);
    let translation = dir.join("locales/de-DE.ftl");
    let increment = format!("d-{} = Erhöhen\n", id_of(&dir, "increment@Counter"));
    std::fs::write(
        &translation,
        format!("{increment}\nd-zzzzzzzz = Verringern\n"),
    )
    .unwrap();

    track(scratch.path());
    let (passed, stderr) = check(&dir, true);
    assert!(
        !passed,
        "a translation of a word no message has is an error:\n{stderr}"
    );
    assert!(
        stderr.contains("locales/de-DE.ftl translates words the source does not have: d-zzzzzzzz"),
        "{stderr}"
    );
    let written = std::fs::read_to_string(&translation).unwrap();
    assert!(
        written.contains("d-zzzzzzzz = Verringern"),
        "writing keeps the translator's own word:\n{written}"
    );
    assert!(written.contains(&increment), "{written}");

    std::fs::write(&translation, increment).unwrap();
    let (passed, stderr) = check(&dir, true);
    assert!(passed, "every translated word is the source's:\n{stderr}");
}

/// The standard library is read from its source like any package: run in a checkout, the tool
/// compiles against the checkout's, so an edit of it is what the next command sees, without
/// rebuilding the tool. Run outside one, it has the packaged copy.
#[test]
fn an_edit_of_the_standard_library_in_a_checkout_is_what_the_tool_compiles_against() {
    let scratch = tempfile::tempdir().unwrap();
    let tree = scratch.path().join("tree");
    let lib = tree.join(tilolang::stdlib::IN_TREE);
    std::fs::create_dir_all(&lib).unwrap();
    std::fs::write(lib.join("app.ids"), tilolang::stdlib::IDS).unwrap();
    std::fs::write(
        lib.join("app.tl"),
        format!(
            "{}\n/// A number standing as the title of a page.\ntemplate view big_number(n: Int) {{\n    ui.Text(\"{{n}}\", role: .title, numeric: true)\n}}\n",
            tilolang::stdlib::SOURCE
        ),
    )
    .unwrap();
    let dir = tree.join("apps/tl/counter");
    copy_package(&packages().join("counter"), &dir);
    let source = dir.join("app.tl");
    let text = std::fs::read_to_string(&source).unwrap();
    let shown = "ui.Text(\"{c.value}\", role: .title, numeric: true)";
    assert!(text.contains(shown), "the counter shows its value:\n{text}");
    std::fs::write(&source, text.replace(shown, "std.big_number(c.value)")).unwrap();

    let run = |cwd: &Path| {
        let output = Command::new(env!("CARGO_BIN_EXE_tilolang"))
            .arg("check")
            .arg(&dir)
            .current_dir(cwd)
            .output_locked()
            .unwrap();
        (
            output.status.success(),
            String::from_utf8_lossy(&output.stderr).into_owned(),
        )
    };
    let (passed, said) = run(&dir);
    assert!(passed, "the checkout's library has `big_number`:\n{said}");
    let (passed, said) = run(scratch.path());
    assert!(!passed, "the packaged library has no `big_number`");
    assert!(said.contains("big_number"), "{said}");

    std::fs::write(
        lib.join("app.tl"),
        "app tilo.std \"Standard library\"\n\nview broken(\n",
    )
    .unwrap();
    let (passed, said) = run(&tree);
    assert!(
        !passed,
        "a library that does not parse is no library to compile against"
    );
    assert!(
        said.contains("does not compile") && said.contains("app.tl"),
        "it says the checkout's library is what failed, and where: {said}"
    );
}

/// Runs `check` on `dir`, writing with `--write-ids` when `write`: whether it passed, and what it
/// said.
fn check(dir: &Path, write: bool) -> (bool, String) {
    let mut command = Command::new(env!("CARGO_BIN_EXE_tilolang"));
    command.arg("check").arg(dir);
    if write {
        command.arg("--write-ids");
    }
    let output = command.output_locked().unwrap();
    (
        output.status.success(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

/// The counter at `dir` without its decrement: the action, and the button that ran it.
fn drop_decrement(dir: &Path) {
    let source = dir.join("app.tl");
    let text = std::fs::read_to_string(&source).unwrap();
    let action = "/// Take one away from the counter.\naction decrement(c: Counter) (icon: .minus) {\n    c.value -= 1\n}\n\n";
    assert!(
        text.contains(action),
        "the counter declares decrement:\n{text}"
    );
    let text = text.replacen(action, "", 1);
    let button = "        button(decrement(c)) as minus\n";
    assert!(text.contains(button), "a button runs decrement:\n{text}");
    std::fs::write(&source, text.replacen(button, "", 1)).unwrap();
}

/// The package at `dir` declares the app `app` in its header.
fn rename_app(dir: &Path, app: &str) {
    let source = dir.join("app.tl");
    let text = std::fs::read_to_string(&source).unwrap();
    std::fs::write(
        &source,
        text.replacen("app so.tilo.lang.counter", &format!("app {app}"), 1),
    )
    .unwrap();
}

/// `root` as a git checkout whose files are tracked: `git ls-files` is where a check reads the
/// locks it compares with.
fn track(root: &Path) {
    for args in [["init", "-q"], ["add", "-A"]] {
        let git = Command::new("git")
            .args(args)
            .current_dir(root)
            .status()
            .unwrap();
        assert!(git.success(), "git {args:?} in {}", root.display());
    }
}

/// The counter copied to `root/<rel>` as an app of its own, holding the counter's ids and a
/// declaration its lock lacks: a check that writes would write it. Returns the package and the
/// lock's text before.
fn copied_lock(root: &Path, rel: &str) -> (PathBuf, String) {
    let dir = root.join(rel);
    copy_package(&packages().join("counter"), &dir);
    let source = dir.join("app.tl");
    let text = std::fs::read_to_string(&source).unwrap();
    let app = rel.rsplit('/').next().unwrap();
    let text = text.replacen("app so.tilo.lang.counter", &format!("app so.tilo.{app}"), 1);
    std::fs::write(
        &source,
        format!("{text}\n/// A mark the lock lacks.\ntype Mark (label: \"Mark\") {{\n    name: Text\n}}\n"),
    )
    .unwrap();
    let before = std::fs::read_to_string(dir.join("app.ids")).unwrap();
    track(root);
    (dir, before)
}

/// The package `rel` of the checkout `root`, staged as the commit hook stages it: the index's
/// files under `out/<rel>`, with the working lock's extra entries merged in.
fn staged_ids_package(root: &Path, rel: &str, out: &Path) {
    std::fs::create_dir_all(out).unwrap();
    let script =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../tools/hooks/staged_ids_package.sh");
    let staged = Command::new("bash")
        .arg(script)
        .arg(rel)
        .arg(out)
        .current_dir(root)
        .output_locked()
        .unwrap();
    assert!(
        staged.status.success(),
        "{}",
        String::from_utf8_lossy(&staged.stderr)
    );
}

/// The id the package's lock gives the declaration `name`.
fn id_of(dir: &Path, name: &str) -> String {
    let ids = std::fs::read_to_string(dir.join("app.ids")).unwrap();
    let entry = format!("{name} = ");
    ids.lines()
        .find_map(|line| line.strip_prefix(&entry))
        .unwrap_or_else(|| panic!("`{name}` has an id in app.ids:\n{ids}"))
        .trim()
        .to_owned()
}
