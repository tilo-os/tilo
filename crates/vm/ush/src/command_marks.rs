//! Marking commands for Terminal: where each command starts and ends, with its
//! command line, working directory and exit status, written into the pty stream as marks
//! only Terminal can read.
//!
//! Terminal names a key per session (`"commands"` in `open-session`). The program that marks
//! the session's runs is handed it on a socket at [`KEY_FD`] ([`hand_key`]), never in an
//! environment `/proc` shows to every program of the account. A `bash` shell's rc file
//! ([`crate::shell_start::bash_rc`]) reads it there, and a `DEBUG` trap and a
//! `PROMPT_COMMAND` write
//!
//! ```text
//! ESC ] 133 ; A ; k=<key> BEL                                       the prompt is shown
//! ESC ] 133 ; C ; k=<key> ; cmd=<b64> ; cwd=<b64> ; t=<n> BEL       a command line starts
//! ESC ] 133 ; D ; <status> ; k=<key> ; t=<n> BEL                    it ended with <status>
//! ```
//!
//! The rc file reads the key into a shell variable it does not export and closes the descriptor
//! before anything runs, so no program the session runs can write a mark Terminal believes. `t`
//! is the command's number in the shell's history, so an empty line writes none.

use std::io::Write as _;
use std::os::fd::{AsRawFd as _, FromRawFd as _, RawFd};
use std::os::unix::process::CommandExt as _;
use std::path::Path;

/// The descriptor a session's key arrives on, and the flag that tells ush's own programs so.
pub const KEY_FD: RawFd = 9;
pub const KEY_ARG: &str = "--marks";
/// The variable a parent may still put a key in. Ush reads nothing from it and starts no
/// program with it.
pub const KEY_ENV: &str = "TILO_USH_MARKS";

/// Hand `key` to the program `cmd` starts at [`KEY_FD`], on a socket only it holds an end of:
/// no environment holds the key, and `/proc` does not reopen a socket.
///
/// # Errors
///
/// No socket could be made.
pub fn hand_key(cmd: &mut std::process::Command, key: &str) -> std::io::Result<()> {
    let (read, mut write) = std::os::unix::net::UnixStream::pair()?;
    write.write_all(key.as_bytes())?;
    // SAFETY: between fork and exec the child only calls `dup2` and `fcntl`, which are
    // async-signal-safe; `read` lives in the closure, so its descriptor is open until then.
    unsafe {
        cmd.pre_exec(move || {
            if libc::dup2(read.as_raw_fd(), KEY_FD) < 0 || libc::fcntl(KEY_FD, libc::F_SETFD, 0) < 0
            {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    Ok(())
}

/// The key [`hand_key`] gave this process, read once; its descriptor is closed after.
#[must_use]
pub fn take_key() -> Option<String> {
    tilo_process::descriptor::open(KEY_FD)?;
    // SAFETY: [`KEY_ARG`] says [`KEY_FD`] is the key's socket, which this process alone holds.
    let key = std::io::read_to_string(unsafe { std::fs::File::from_raw_fd(KEY_FD) }).ok()?;
    valid_key(&key).then_some(key)
}

/// Whether `key` may mark a session's runs: 16 to 64 ASCII letters and
/// digits, so it is safe inside a mark and a shell word.
#[must_use]
pub fn valid_key(key: &str) -> bool {
    (16..=64).contains(&key.len()) && key.bytes().all(|b| b.is_ascii_alphanumeric())
}

#[must_use]
pub fn is_bash(shell: &Path) -> bool {
    shell.file_name().is_some_and(|name| name == "bash")
}

/// The rc file's first lines: the key, read from [`KEY_FD`] into a variable no program is
/// given, then the descriptor closed, before the person's files run.
pub(crate) const KEY_READ: &str =
    "unset __ush_marks_key\nIFS= read -r __ush_marks_key <&9\nexec 9<&-\n";

pub(crate) const MARKS: &str = r#"__ush_marks_armed=0
__ush_marks_ran=0
__ush_marks_seen=
__ush_marks_b64() { printf '%s' "$1" | base64 | tr -d '\n'; }
# The number and the line of the command being run, from the shell's own
# history: 0 and nothing when the history holds neither.
__ush_marks_read() {
  __ush_marks_number=0
  __ush_marks_line=
  local entry=${1-$(HISTTIMEFORMAT= builtin history 1)}
  entry=${entry#"${entry%%[![:space:]]*}"}
  __ush_marks_number=${entry%%[![:digit:]]*}
  __ush_marks_number=${__ush_marks_number:-0}
  __ush_marks_line=${entry#"$__ush_marks_number"}
  __ush_marks_line=${__ush_marks_line#"${__ush_marks_line%%[![:space:]]*}"}
}
# A command line starts: the history number says which, so a line that runs
# nothing (an empty one, `exit`) marks no run, and Terminal can tell a line
# its own `run` typed from one the person typed.
__ush_marks_start() {
  __ush_marks_seen=$__ush_marks_number
  __ush_marks_ran=1
  printf '\033]133;C;k=%s;cmd=%s;cwd=%s;t=%s\007' "$__ush_marks_key" \
    "$(__ush_marks_b64 "$__ush_marks_line")" "$(__ush_marks_b64 "$PWD")" \
    "$__ush_marks_number"
}
__ush_marks_pre() {
  [ "$__ush_marks_armed" = 1 ] || return 0
  case "$BASH_COMMAND" in __ush_marks_post*) return 0 ;; esac
  __ush_marks_armed=0
  __ush_marks_read
  if [ "$__ush_marks_number" = 0 ] || [ "$__ush_marks_number" = "$__ush_marks_seen" ]; then
    return 0
  fi
  __ush_marks_start
}
__ush_marks_post() {
  local status=$?
  if [ "$__ush_marks_ran" = 1 ]; then
    printf '\033]133;D;%s;k=%s;t=%s\007' "$status" "$__ush_marks_key" "$__ush_marks_seen"
    __ush_marks_ran=0
  fi
  __ush_marks_read
  if [ "$__ush_marks_number" = 0 ] || [ "$__ush_marks_number" = "$__ush_marks_seen" ]; then
    printf '\033]133;A;k=%s\007' "$__ush_marks_key"
    __ush_marks_armed=1
    return $status
  fi
  __ush_marks_start
  __ush_marks_pre
  return $status
}
PROMPT_COMMAND="__ush_marks_post${PROMPT_COMMAND:+;$PROMPT_COMMAND}"
trap '__ush_marks_pre' DEBUG
"#;

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine as _;
    use tilo_test_env::SpawnUnderEnvLock as _;

    tilo_test_env::scenario! {
        /// The run marks a session's shell writes for Terminal, and their key.
        fn a_run_key_marks_each_run_and_stays_hidden;

        phase keys_are_letters_and_digits_of_a_fair_length;
        {
            assert!(valid_key("abcdefghij012345"));
            assert!(!valid_key("short"));
            assert!(!valid_key("abcdefghij01234;"));
            assert!(!valid_key(&"a".repeat(65)));
            assert!(is_bash(Path::new("/usr/bin/bash")));
            assert!(!is_bash(Path::new("/usr/bin/zsh")));
        }

        phase bash_marks_each_run_and_hides_the_key;
        {
            let Ok(bash) = which("bash") else {
                eprintln!("no bash on this machine; the marks are not exercised");
                return;
            };
            let home = tempfile::tempdir().unwrap();
            let rc = home.path().join("runs.bash");
            std::fs::write(&rc, crate::shell_start::bash_rc(true)).unwrap();
            std::fs::write(home.path().join(".bashrc"), "env > ~/bashrc-saw\n").unwrap();
            let key = "k3y0fth1ss3ss10n";
            let mut bash = std::process::Command::new(bash);
            hand_key(&mut bash, key).unwrap();
            let output = bash
                .args(["--rcfile", rc.to_str().unwrap(), "-i"])
                .env("HOME", home.path())
                .env("HISTFILE", home.path().join("history"))
                .current_dir(home.path())
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::null())
                .spawn_locked()
                .and_then(|mut child| {
                    use std::io::Write as _;
                    child.stdin.take().unwrap().write_all(
                        b"echo hello | tr h j\nfalse\nenv | grep -c k3y0fth1ss3ss10n; cat <&9\nexit\n",
                    )?;
                    child.wait_with_output()
                })
                .unwrap();
            let out = String::from_utf8_lossy(&output.stdout);
            let b64 = |s: &str| base64::engine::general_purpose::STANDARD.encode(s);
            let cwd = b64(&home.path().display().to_string());
            let started = |line: &str, number: &str| {
                format!(
                    "\x1b]133;C;k={key};cmd={};cwd={cwd};t={number}\x07",
                    b64(line)
                )
            };
            let commands = [
                ("echo hello | tr h j", 1, 0),
                ("false", 2, 1),
                ("env | grep -c k3y0fth1ss3ss10n; cat <&9", 3, 1),
            ];
            for (line, number, status) in commands {
                let mark = started(line, &number.to_string());
                let ended = format!("\x1b]133;D;{status};k={key};t={number}\x07");
                assert!(out.contains(&mark), "{line} starts: {out:?}");
                assert!(out.contains(&ended), "{line} ends: {out:?}");
            }
            assert!(out.contains("jello"), "{out:?}");
            assert!(
                out.contains(&format!(
                    "{}0\n",
                    started("env | grep -c k3y0fth1ss3ss10n; cat <&9", "3")
                )),
                "no program sees the key: {out:?}"
            );
            let bashrc = std::fs::read_to_string(home.path().join("bashrc-saw")).unwrap();
            assert!(!bashrc.contains(key), "a program .bashrc starts: {bashrc}");
            assert!(out.contains(&format!("\x1b]133;A;k={key}\x07")), "{out:?}");
        }
    }

    fn which(program: &str) -> Result<std::path::PathBuf, ()> {
        std::env::var_os("PATH")
            .into_iter()
            .flat_map(|paths| std::env::split_paths(&paths).collect::<Vec<_>>())
            .map(|dir| dir.join(program))
            .find(|path| path.is_file())
            .ok_or(())
    }
}
